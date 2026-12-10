// Copyright 2026 Protocol Labs
// SPDX-License-Identifier: Apache-2.0, MIT

use std::collections::HashMap;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use cid::Cid;
use fvm::call_manager::{CallManager, DefaultCallManager};
use fvm::engine::EnginePool;
use fvm::executor::Executor;
use fvm::kernel::{ActorOps, BlockRegistry};
use fvm::machine::{DefaultMachine, Machine, NetworkConfig};
use fvm::state_tree::ActorState;
use fvm::{DefaultKernel, Kernel};
use fvm_integration_tests::bundle;
use fvm_integration_tests::dummy::DummyExterns;
use fvm_integration_tests::tester::BasicTester;
use fvm_ipld_blockstore::MemoryBlockstore;
use fvm_ipld_encoding::CborStore;
use fvm_ipld_hamt::Hamt;
use fvm_shared::HAMT_BIT_WIDTH;
use fvm_shared::address::Address;
use fvm_shared::econ::TokenAmount;
use fvm_shared::state::{ActorStateV6, ActorTypes, StateRoot, StateTreeVersion};
use fvm_shared::version::NetworkVersion;
use multihash_codetable::{Code, MultihashDigest};

use super::{DEFAULT_GAS, create_bls_account, create_multisig, import_custom_bundle};

const ACTORS_RELEASE: &str = "v20.0.0-rc1";

fn download_release_asset(name: &str) -> Result<Vec<u8>> {
    let url = format!(
        "https://github.com/filecoin-project/builtin-actors/releases/download/{ACTORS_RELEASE}/{name}"
    );
    let output = Command::new("curl")
        .args(["-fsSL", "--retry", "3", &url])
        .output()
        .with_context(|| format!("downloading {url}"))?;
    ensure!(
        output.status.success(),
        "{url}: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output.stdout)
}

fn import_v20_bundle(store: &MemoryBlockstore) -> Result<Cid> {
    if let Some(path) = std::env::var_os("FVM_ACTORS_BUNDLE") {
        return import_custom_bundle(store, path);
    }
    let car = download_release_asset("builtin-actors-mainnet.car")?;
    let checksum = download_release_asset("builtin-actors-mainnet.sha256")?;
    let digest = hex::encode(Code::Sha2_256.digest(&car).digest());
    ensure!(
        std::str::from_utf8(&checksum)?.split_whitespace().next() == Some(digest.as_str()),
        "SHA-256 mismatch for the {ACTORS_RELEASE} mainnet bundle"
    );
    bundle::import_bundle(store, &car)
}

// A message can succeed with the right in-memory code even if V6 persists the wrong type.
// Check the flushed names and compare a fresh machine's code lookups with the supplied CAR.
#[test]
fn v6_actor_creation_and_code_cids() -> Result<()> {
    let store = MemoryBlockstore::default();
    let bundle_root = import_v20_bundle(&store)?;
    let (_, data): (u32, Cid) = store.get_cbor(&bundle_root)?.context("missing manifest")?;
    let entries: Vec<(String, Cid)> = store.get_cbor(&data)?.context("missing manifest data")?;
    let multisig_code = entries
        .iter()
        .find(|(name, _)| name == "multisig")
        .context("bundle has no multisig")?
        .1;
    let actor_types = ActorTypes {
        actors_version: 20,
        manifest: bundle_root,
    };
    let nv = NetworkVersion::V30;
    let mut tester = BasicTester::new_v6(nv, actor_types.clone(), store)?;
    let (sender_id, _) = tester.create_account()?;
    let sender = Address::new_id(sender_id);

    // The tester starts with only a few builtins. A code lookup needs an actor ID
    // for every remaining type, but never calls a method on those actors.
    let tree = tester
        .state_tree
        .as_mut()
        .context("missing test state tree")?;
    let mut ids = HashMap::new();
    tree.flush()?;
    tree.for_each(|addr, actor| {
        ids.insert(actor.code, addr.id()?);
        Ok(())
    })?;
    for (name, code) in &entries {
        if name != "multisig" && !ids.contains_key(code) {
            let id = tree.register_new_address(&Address::new_actor(name.as_bytes()))?;
            tree.set_actor(id, ActorState::new_empty(*code, None));
            ids.insert(*code, id);
        }
    }
    tester.instantiate_machine(DummyExterns)?;
    let recipient = create_bls_account(&mut tester, sender)?;
    let multisig = create_multisig(&mut tester, sender, multisig_code)?;
    let mut executor = tester.executor.take().context("missing test executor")?;
    #[expect(deprecated, reason = "checks V6 starts without an override")]
    let host_override = executor.context().network.builtin_actors_override;
    assert!(host_override.is_none());
    let account_id = executor
        .state_tree()
        .lookup_id(&recipient)?
        .context("missing BLS account")?;
    let root = executor.flush()?;
    let store = executor
        .into_machine()
        .context("missing test machine")?
        .into_store()
        .into_inner();

    let state: StateRoot = store.get_cbor(&root)?.context("missing state root")?;
    assert_eq!(state.version, StateTreeVersion::V6);
    assert_eq!(
        store.get_cbor::<ActorTypes>(&state.info)?,
        Some(actor_types)
    );
    let network = NetworkConfig::new(nv);
    let machine = DefaultMachine::new(&network.for_epoch(0, 0, root), store, DummyExterns)?;
    let pool = EnginePool::new((&network).into())?;
    let manager = DefaultCallManager::new(
        machine,
        pool.acquire(),
        DEFAULT_GAS,
        sender_id,
        sender,
        Some(sender_id),
        sender,
        0,
        TokenAmount::default(),
    );
    let kernel = DefaultKernel::new(
        manager,
        BlockRegistry::default(),
        sender_id,
        sender_id,
        0,
        TokenAmount::default(),
        true,
    );
    let actors = Hamt::<_, ActorStateV6>::load_with_bit_width(
        &state.actors,
        kernel.machine().blockstore(),
        HAMT_BIT_WIDTH,
    )?;
    for (name, expected) in &entries {
        let id = match name.as_str() {
            "account" => account_id,
            "multisig" => multisig.id()?,
            _ => ids[expected],
        };
        let actor = actors
            .get(&Address::new_id(id).to_bytes())?
            .with_context(|| format!("missing {name} actor at ID {id}"))?;
        assert_eq!(&actor.type_name, name, "stored type for actor {id}");
        if name == "system" {
            assert_eq!(actor.state, fvm_shared::EMPTY_ARR_CID);
        }
        assert_eq!(
            kernel.get_actor_code_cid(id)?,
            *expected,
            "code CID for {name} at actor {id}"
        );
    }
    Ok(())
}
