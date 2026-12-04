// Copyright 2021-2023 Protocol Labs
// SPDX-License-Identifier: Apache-2.0, MIT
use std::collections::HashMap;

use anyhow::{Context, anyhow, ensure};
use cid::Cid;
use fvm_ipld_blockstore::Blockstore;
use fvm_ipld_encoding::CborStore;

const ACCOUNT_ACTOR_NAME: &str = "account";
const INIT_ACTOR_NAME: &str = "init";
const SYSTEM_ACTOR_NAME: &str = "system";
const PLACEHOLDER_ACTOR_NAME: &str = "placeholder";
const EAM_ACTOR_NAME: &str = "eam";
const ETHACCOUNT_ACTOR_NAME: &str = "ethaccount";

/// A mapping of builtin actor CIDs to their respective types.
pub struct Manifest {
    account_code: Cid,
    placeholder_code: Cid,
    system_code: Cid,
    init_code: Cid,
    eam_code: Cid,
    ethaccount_code: Cid,

    by_id: HashMap<u32, Cid>,
    by_code: HashMap<Cid, (u32, String)>,
    by_name: HashMap<String, Cid>,
}

/// Create an "id CID" (for testing).
#[cfg(any(feature = "testing", test))]
const fn id_cid(name: &[u8]) -> Cid {
    use std::mem;

    use cid::multihash::Multihash;
    use fvm_shared::{IDENTITY_HASH, IPLD_RAW};

    // This code is ugly because const fns are a bit ugly right now:
    //
    // 1. Compiler can't drop the result, we need to forget it manually.
    //    https://doc.rust-lang.org/error-index.html#E0493
    // 2. We can't unwrap, we need to explicitly panic.
    // 3. Rust can't figure out that "panic" will prevent a drop of the error case.
    let result = Multihash::wrap(IDENTITY_HASH, name);
    let k = if let Ok(mh) = &result {
        Cid::new_v1(IPLD_RAW, *mh)
    } else {
        panic!();
    };
    mem::forget(result); // This is const, so we don't really care about "leaks".

    k
}

impl Manifest {
    #[cfg(any(feature = "testing", test))]
    pub const DUMMY_CODES: &'static [(&'static str, Cid)] = &[
        ("system", id_cid(b"fil/test/system")),
        ("init", id_cid(b"fil/test/init")),
        ("eam", id_cid(b"fil/test/eam")),
        ("ethaccount", id_cid(b"fil/test/ethaccount")),
        ("cron", id_cid(b"fil/test/cron")),
        ("account", id_cid(b"fil/test/account")),
        ("placeholder", id_cid(b"fil/test/placeholder")),
    ];

    #[cfg(any(feature = "testing", test))]
    pub fn dummy() -> Self {
        Self::new(Self::DUMMY_CODES.iter().copied()).unwrap()
    }

    /// Load the entries of a manifest with the given format version.
    pub fn load<B: Blockstore>(bs: &B, root_cid: &Cid, ver: u32) -> anyhow::Result<Manifest> {
        if ver != 1 {
            return Err(anyhow!("unsupported manifest version {}", ver));
        }

        let vec: Vec<(String, Cid)> = match bs.get_cbor(root_cid)? {
            Some(vec) => vec,
            None => {
                return Err(anyhow!("cannot find manifest root cid {}", root_cid));
            }
        };

        Manifest::new(vec)
    }

    /// Load the bundle manifest linked by a V6 state's `ActorTypes`.
    pub(crate) fn load_v6(store: &impl Blockstore, manifest_root: &Cid) -> anyhow::Result<Self> {
        let (version, data): (u32, Cid) = store
            .get_cbor(manifest_root)?
            .with_context(|| format!("cannot find manifest root {manifest_root}"))?;
        let manifest = Self::load(store, &data, version)?;

        // Each position has its own ID. A shorter lookup table means two entries shared a key.
        ensure!(
            manifest.by_name.len() == manifest.by_id.len(),
            "duplicate actor name in manifest {manifest_root}"
        );
        ensure!(
            manifest.by_code.len() == manifest.by_id.len(),
            "duplicate actor code CID in manifest {manifest_root}"
        );
        for name in manifest.by_name.keys() {
            ensure!(
                (1..=16).contains(&name.len())
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()),
                "invalid actor name {name:?} in manifest {manifest_root}"
            );
        }
        Ok(manifest)
    }

    /// Construct a new manifest from actor name/cid tuples.
    pub fn new(iter: impl IntoIterator<Item = (impl Into<String>, Cid)>) -> anyhow::Result<Self> {
        let mut by_name = HashMap::new();
        let mut by_id = HashMap::new();
        let mut by_code = HashMap::new();

        // Actors are indexed sequentially, starting at 1, in the order in which they appear in the
        // manifest. 0 is reserved for "everything else" (i.e., not a builtin actor).
        for ((name, code_cid), id) in iter.into_iter().zip(1u32..) {
            let name = name.into();
            by_id.insert(id, code_cid);
            by_code.insert(code_cid, (id, name.clone()));
            by_name.insert(name, code_cid);
        }

        let account_code = *by_name
            .get(ACCOUNT_ACTOR_NAME)
            .context("manifest missing account actor")?;

        let system_code = *by_name
            .get(SYSTEM_ACTOR_NAME)
            .context("manifest missing system actor")?;

        let init_code = *by_name
            .get(INIT_ACTOR_NAME)
            .context("manifest missing init actor")?;

        let placeholder_code = *by_name
            .get(PLACEHOLDER_ACTOR_NAME)
            .context("manifest missing placeholder actor")?;

        let eam_code = *by_name
            .get(EAM_ACTOR_NAME)
            .context("manifest missing eam actor")?;

        let ethaccount_code = *by_name
            .get(ETHACCOUNT_ACTOR_NAME)
            .context("manifest missing ethaccount actor")?;

        Ok(Self {
            account_code,
            system_code,
            init_code,
            placeholder_code,
            eam_code,
            ethaccount_code,
            by_id,
            by_code,
            by_name,
        })
    }

    /// Resolve a manifest name to its Wasm code CID.
    pub fn code_by_name(&self, name: &str) -> Option<&Cid> {
        self.by_name.get(name)
    }

    /// Resolve a Wasm code CID to its manifest name.
    pub fn name_by_code(&self, code: &Cid) -> Option<&str> {
        self.by_code.get(code).map(|(_, name)| name.as_str())
    }

    /// Returns the code CID for a builtin actor, given the actor's ID.
    pub fn code_by_id(&self, id: u32) -> Option<&Cid> {
        self.by_id.get(&id)
    }

    /// Returns the actor code's ID if it's a builtin actor. Otherwise, returns 0.
    pub fn id_by_code(&self, code: &Cid) -> u32 {
        self.by_code.get(code).map_or(0, |(id, _)| *id)
    }

    /// Returns true id the passed code CID is the account actor.
    pub fn is_account_actor(&self, cid: &Cid) -> bool {
        &self.account_code == cid
    }

    /// Returns true id the passed code CID is the placeholder actor.
    pub fn is_placeholder_actor(&self, cid: &Cid) -> bool {
        &self.placeholder_code == cid
    }

    /// Returns true id the passed code CID is the EthAccount actor.
    pub fn is_ethaccount_actor(&self, cid: &Cid) -> bool {
        &self.ethaccount_code == cid
    }

    pub fn builtin_actor_codes(&self) -> impl Iterator<Item = &Cid> {
        self.by_id.values()
    }

    /// Returns the code CID for the account actor.
    pub fn get_account_code(&self) -> &Cid {
        &self.account_code
    }

    /// Returns the code CID for the init actor.
    pub fn get_init_code(&self) -> &Cid {
        &self.init_code
    }

    /// Returns the code CID for the system actor.
    pub fn get_system_code(&self) -> &Cid {
        &self.system_code
    }

    /// Returns the code CID for the eam actor.
    pub fn get_eam_code(&self) -> &Cid {
        &self.eam_code
    }

    /// Returns the code CID for the system actor.
    pub fn get_placeholder_code(&self) -> &Cid {
        &self.placeholder_code
    }

    /// Returns the code CID for the Ethereum Account actor.
    pub fn get_ethaccount_code(&self) -> &Cid {
        &self.ethaccount_code
    }
}

#[cfg(test)]
mod tests {
    use fvm_ipld_blockstore::MemoryBlockstore;
    use multihash_codetable::Code::Blake2b256;

    use super::*;

    fn store_manifest(
        store: &MemoryBlockstore,
        entries: &[(&str, Cid)],
        version: u32,
    ) -> (Cid, Cid) {
        let data = store.put_cbor(&entries, Blake2b256).unwrap();
        let root = store.put_cbor(&(version, data), Blake2b256).unwrap();
        (root, data)
    }

    #[test]
    fn v6_resolves_names_and_preserves_type_ids() {
        // An actor's persisted name and the numeric ID returned by syscalls must select the same code.
        let store = MemoryBlockstore::default();
        let mut entries = Manifest::DUMMY_CODES.to_vec();
        entries.push(("0123456789abcdef", id_cid(b"custom")));
        let (root, _) = store_manifest(&store, &entries, 1);
        let manifest = Manifest::load_v6(&store, &root).unwrap();
        for ((name, code), id) in entries.into_iter().zip(1u32..) {
            assert_eq!(manifest.code_by_name(name), Some(&code));
            assert_eq!(manifest.name_by_code(&code), Some(name));
            assert_eq!(manifest.code_by_id(id), Some(&code));
            assert_eq!(manifest.id_by_code(&code), id);
        }
    }

    #[test]
    fn v6_rejects_ambiguous_or_invalid_actor_names() {
        // V6 needs a unique name for every code it writes. Historical manifests used positional IDs.
        let store = MemoryBlockstore::default();
        let extra = id_cid(b"extra");
        for entry in [
            ("account", extra),
            ("alias", Manifest::dummy().account_code),
            ("", extra),
            ("Bad", extra),
            ("é", extra),
            ("morethan16letters", extra),
        ] {
            let mut entries = Manifest::DUMMY_CODES.to_vec();
            entries.push(entry);
            let (root, data) = store_manifest(&store, &entries, 1);
            assert!(Manifest::load_v6(&store, &root).is_err(), "{entry:?}");
            let legacy = Manifest::load(&store, &data, 1).unwrap();
            assert_eq!(legacy.id_by_code(&entry.1), entries.len() as u32);
        }
    }

    #[test]
    fn v6_requires_manifest_version_one_and_builtin_types() {
        // The version belongs to the manifest root. The entries block itself carries no version.
        let store = MemoryBlockstore::default();
        let (unsupported, _) = store_manifest(&store, Manifest::DUMMY_CODES, 2);
        assert!(Manifest::load_v6(&store, &unsupported).is_err());
        let entries = &Manifest::DUMMY_CODES[1..]; // Omit the system actor.
        let (missing_system, _) = store_manifest(&store, entries, 1);
        assert!(Manifest::load_v6(&store, &missing_system).is_err());
    }
}
