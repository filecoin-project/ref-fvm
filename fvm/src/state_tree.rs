// Copyright 2021-2023 Protocol Labs
// Copyright 2019-2022 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use std::cell::RefCell;
use std::sync::Arc;

use anyhow::{Context as _, anyhow};
use cid::Cid;
use fvm_ipld_blockstore::Blockstore;
use fvm_ipld_encoding::CborStore;
use fvm_ipld_hamt::Hamt;
use fvm_shared::address::{Address, Payload};
use fvm_shared::state::{ActorStateV6, ActorTypes, StateInfo0, StateRoot};
use fvm_shared::{ActorID, HAMT_BIT_WIDTH};

pub use fvm_shared::state::{ActorState, StateTreeVersion};

use crate::history_map::HistoryMap;
use crate::init_actor::State as InitActorState;
use crate::kernel::{ClassifyResult, ExecutionError, Result};
use crate::machine::Manifest;

enum ActorHamt<S> {
    V5(Hamt<S, ActorState>),
    V6 {
        hamt: Hamt<S, ActorStateV6>,
        manifest: Arc<Manifest>,
    },
}

fn resolve_actor(manifest: &Manifest, actor: &ActorStateV6) -> anyhow::Result<ActorState> {
    let code = manifest.code_by_name(&actor.type_name).with_context(|| {
        format!(
            "actor type {:?} is missing from the manifest",
            actor.type_name
        )
    })?;
    Ok(ActorState {
        code: *code,
        state: actor.state,
        sequence: actor.sequence,
        balance: actor.balance.clone(),
        delegated_address: actor.delegated_address,
    })
}

impl<S: Blockstore> ActorHamt<S> {
    fn get(&self, key: &[u8]) -> anyhow::Result<Option<ActorState>> {
        match self {
            Self::V5(hamt) => Ok(hamt.get(key)?.cloned()),
            Self::V6 { hamt, manifest } => hamt
                .get(key)?
                .map(|actor| resolve_actor(manifest, actor))
                .transpose(),
        }
    }

    fn apply(&mut self, key: Vec<u8>, actor: Option<&ActorState>) -> anyhow::Result<()> {
        match (self, actor) {
            (Self::V5(hamt), Some(actor)) => {
                hamt.set(key.into(), actor.clone())?;
            }
            (Self::V6 { hamt, manifest }, Some(actor)) => {
                let name = manifest.name_by_code(&actor.code).with_context(|| {
                    format!("actor code {} is missing from the manifest", actor.code)
                })?;
                hamt.set(
                    key.into(),
                    ActorStateV6 {
                        type_name: name.to_owned(),
                        state: actor.state,
                        sequence: actor.sequence,
                        balance: actor.balance.clone(),
                        delegated_address: actor.delegated_address,
                    },
                )?;
            }
            (Self::V5(hamt), None) => {
                hamt.delete(&key)?;
            }
            (Self::V6 { hamt, .. }, None) => {
                hamt.delete(&key)?;
            }
        }
        Ok(())
    }
}

/// State tree implementation using hamt. This structure is not threadsafe and should only be used
/// in sync contexts.
///
/// FVM 4 starts at state tree V5. Historical execution on V0–V4 uses earlier VMs.
pub struct StateTree<S> {
    hamt: ActorHamt<S>,

    version: StateTreeVersion,
    info: Option<Cid>,

    /// An actor-state cache that internally keeps an undo history.
    actor_cache: RefCell<HistoryMap<ActorID, ActorCacheEntry>>,
    /// An actor-address cache that internally keeps an undo history.
    resolve_cache: RefCell<HistoryMap<Address, ActorID>>,
    /// Snapshot layers. Each layer contains points in the actor/resolve cache histories to which
    /// said caches will be reverted on revert.
    layers: Vec<StateSnapLayer>,
}

/// An entry in the actor cache.
#[derive(Eq, PartialEq)]
struct ActorCacheEntry {
    /// True if this is a change that should be flushed.
    dirty: bool,
    /// The cached actor, or None if the actor doesn't exist and/or has been deleted.
    actor: Option<ActorState>,
}

/// State snap shot layer.
struct StateSnapLayer {
    /// The actor-cache height at which this snapshot was taken.
    actor_cache_height: usize,
    /// The resolve-cache height at which this snapshot was taken.
    resolve_cache_height: usize,
}

impl<S> StateTree<S>
where
    S: Blockstore,
{
    /// Creates an empty V5 tree. Use [`Self::new_v6`] to supply a V6 bundle.
    pub fn new(store: S, version: StateTreeVersion) -> Result<Self> {
        match version {
            StateTreeVersion::V5 => {}
            StateTreeVersion::V6 => {
                return Err(anyhow!("creating a V6 state tree requires ActorTypes")).or_fatal();
            }
            _ => return Err(anyhow!("unsupported state tree version: {:?}", version)).or_fatal(),
        }
        let info = store
            .put_cbor(
                &StateInfo0::default(),
                multihash_codetable::Code::Blake2b256,
            )
            .context("failed to put state info")
            .or_fatal()?;
        let hamt = Hamt::new_with_bit_width(store, HAMT_BIT_WIDTH);
        Ok(Self::from_hamt(ActorHamt::V5(hamt), version, info))
    }

    /// Creates an empty V6 tree using the bundle manifest linked by `actor_types`.
    pub fn new_v6(store: S, actor_types: &ActorTypes) -> Result<Self> {
        let manifest = Manifest::load_v6(&store, &actor_types.manifest).or_fatal()?;
        let info = store
            .put_cbor(actor_types, multihash_codetable::Code::Blake2b256)
            .context("failed to put ActorTypes")
            .or_fatal()?;
        let hamt = ActorHamt::V6 {
            hamt: Hamt::new_with_bit_width(store, HAMT_BIT_WIDTH),
            manifest: Arc::new(manifest),
        };
        Ok(Self::from_hamt(hamt, StateTreeVersion::V6, info))
    }

    fn from_hamt(hamt: ActorHamt<S>, version: StateTreeVersion, info: Cid) -> Self {
        Self {
            hamt,
            version,
            info: Some(info),
            actor_cache: Default::default(),
            resolve_cache: Default::default(),
            layers: Vec::new(),
        }
    }

    /// Constructor for a hamt state tree given an IPLD store
    pub fn new_from_root(store: S, c: &Cid) -> Result<Self> {
        Self::new_from_root_with_manifest_override(store, c, None)
    }

    pub(crate) fn new_from_root_with_manifest_override(
        store: S,
        c: &Cid,
        manifest_override: Option<Cid>,
    ) -> Result<Self> {
        // Try to load state root, if versioned
        let (version, info, actors) = match store.get_cbor(c) {
            Ok(Some(StateRoot {
                version,
                info,
                actors,
            })) => (version, info, actors),
            Ok(None) => {
                return Err(ExecutionError::Fatal(anyhow!(
                    "failed to find state tree {}",
                    c
                )));
            }
            Err(e) => {
                return Err(ExecutionError::Fatal(anyhow!(
                    "failed to load state tree {}: {}",
                    c,
                    e
                )));
            }
        };

        let hamt = match version {
            StateTreeVersion::V5 => {
                let hamt = Hamt::load_with_bit_width(&actors, store, HAMT_BIT_WIDTH)
                    .context("failed to load state tree")
                    .or_fatal()?;

                ActorHamt::V5(hamt)
            }
            StateTreeVersion::V6 => {
                let actor_types: ActorTypes = store
                    .get_cbor(&info)
                    .with_context(|| format!("failed to decode ActorTypes {info}"))
                    .or_fatal()?
                    .with_context(|| format!("missing ActorTypes {info}"))
                    .or_fatal()?;
                // The root's manifest must be valid even if the host selects another
                // bundle for execution. Flush preserves the original ActorTypes link.
                let mut manifest = Manifest::load_v6(&store, &actor_types.manifest).or_fatal()?;
                if let Some(cid) = manifest_override
                    && cid != actor_types.manifest
                {
                    manifest = Manifest::load_v6(&store, &cid).or_fatal()?;
                }
                let hamt = Hamt::load_with_bit_width(&actors, store, HAMT_BIT_WIDTH)
                    .context("failed to load state tree")
                    .or_fatal()?;
                ActorHamt::V6 {
                    hamt,
                    manifest: Arc::new(manifest),
                }
            }
            _ => return Err(anyhow!("unsupported state tree version: {:?}", version)).or_fatal(),
        };
        Ok(Self::from_hamt(hamt, version, info))
    }

    /// The V6 machine and actor tree share the manifest selected at startup.
    pub(crate) fn actor_manifest(&self) -> Option<&Arc<Manifest>> {
        match &self.hamt {
            ActorHamt::V5(_) => None,
            ActorHamt::V6 { manifest, .. } => Some(manifest),
        }
    }

    /// Retrieve store reference to modify db.
    pub fn store(&self) -> &S {
        match &self.hamt {
            ActorHamt::V5(hamt) => hamt.store(),
            ActorHamt::V6 { hamt, .. } => hamt.store(),
        }
    }

    /// Get actor state from an address. Will be resolved to ID address.
    #[cfg(feature = "testing")]
    pub fn get_actor_by_address(&self, addr: &Address) -> Result<Option<ActorState>> {
        let id = match self.lookup_id(addr)? {
            Some(id) => id,
            None => return Ok(None),
        };
        self.get_actor(id)
    }

    /// Get actor state from an actor ID.
    pub fn get_actor(&self, id: ActorID) -> Result<Option<ActorState>> {
        self.actor_cache
            .borrow_mut()
            .get_or_try_insert_with(id, || {
                // It's not cached/dirty, so we look it up and cache it.
                let key = Address::new_id(id).to_bytes();
                Ok(ActorCacheEntry {
                    dirty: false,
                    actor: self
                        .hamt
                        .get(&key)
                        .with_context(|| format!("failed to lookup actor {}", id))
                        .or_fatal()?,
                })
            })
            .map(|ActorCacheEntry { actor, .. }| actor.clone())
    }

    /// Set actor state with an actor ID.
    pub fn set_actor(&mut self, id: ActorID, actor: ActorState) {
        self.actor_cache.borrow_mut().insert(
            id,
            ActorCacheEntry {
                actor: Some(actor),
                dirty: true,
            },
        )
    }

    /// Get an ID address from any Address
    pub fn lookup_id(&self, addr: &Address) -> Result<Option<ActorID>> {
        if let &Payload::ID(id) = addr.payload() {
            return Ok(Some(id));
        }

        if let Some(&res_address) = self.resolve_cache.borrow().get(addr) {
            return Ok(Some(res_address));
        }

        let (state, _) = InitActorState::load(self)?;

        let a = match state.resolve_address(self.store(), addr)? {
            Some(a) => a,
            None => return Ok(None),
        };

        self.resolve_cache.borrow_mut().insert(*addr, a);

        Ok(Some(a))
    }

    /// Delete actor identified by the supplied ID.
    pub fn delete_actor(&mut self, id: ActorID) {
        // Record that we've deleted the actor.
        self.actor_cache.borrow_mut().insert(
            id,
            ActorCacheEntry {
                dirty: true,
                actor: None,
            },
        );
    }

    /// Mutate and set actor state identified by the supplied ID. Returns a fatal error if the actor
    /// doesn't exist.
    pub fn mutate_actor<F>(&mut self, id: ActorID, mutate: F) -> Result<()>
    where
        F: FnOnce(&mut ActorState) -> Result<()>,
    {
        self.maybe_mutate_actor_id(id, mutate).and_then(|found| {
            if found {
                Ok(())
            } else {
                Err(anyhow!("failed to lookup actor {}", id)).or_fatal()
            }
        })
    }

    /// Try to mutate the actor state identified by the supplied ID, returning false if the actor
    /// doesn't exist.
    pub fn maybe_mutate_actor_id<F>(&mut self, id: ActorID, mutate: F) -> Result<bool>
    where
        F: FnOnce(&mut ActorState) -> Result<()>,
    {
        // Retrieve actor state from address
        let mut act = match self.get_actor(id)? {
            Some(act) => act,
            None => return Ok(false),
        };

        // Apply function of actor state
        mutate(&mut act)?;
        // Set the actor
        self.set_actor(id, act);
        Ok(true)
    }

    /// Register a new address through the init actor.
    pub fn register_new_address(&mut self, addr: &Address) -> Result<ActorID> {
        let (mut state, mut actor) = InitActorState::load(self)?;

        let new_id = state.map_address_to_new_id(self.store(), addr)?;

        // Set state for init actor in store and update root Cid
        actor.state = self
            .store()
            .put_cbor(&state, multihash_codetable::Code::Blake2b256)
            .or_fatal()?;

        self.set_actor(crate::init_actor::INIT_ACTOR_ID, actor);
        self.resolve_cache.borrow_mut().insert(*addr, new_id);

        Ok(new_id)
    }

    /// Begin a new state transaction. Transactions stack.
    pub fn begin_transaction(&mut self) {
        self.layers.push(StateSnapLayer {
            actor_cache_height: self.actor_cache.get_mut().history_len(),
            resolve_cache_height: self.resolve_cache.get_mut().history_len(),
        })
    }

    /// End a transaction, reverting if requested.
    pub fn end_transaction(&mut self, revert: bool) -> Result<()> {
        let layer = self
            .layers
            .pop()
            .context("state snapshots empty")
            .or_fatal()?;
        if revert {
            self.actor_cache
                .get_mut()
                .rollback(layer.actor_cache_height);
            self.resolve_cache
                .get_mut()
                .rollback(layer.resolve_cache_height);
        }
        // When we end the last transaction, discard the undo history.
        if !self.in_transaction() {
            self.actor_cache.get_mut().discard_history();
            self.resolve_cache.get_mut().discard_history();
        }
        Ok(())
    }

    /// Returns true if we're inside of a transaction.
    pub fn in_transaction(&self) -> bool {
        !self.layers.is_empty()
    }

    /// Flush state tree and return Cid root.
    pub fn flush(&mut self) -> Result<Cid> {
        if self.in_transaction() {
            return Err(ExecutionError::Fatal(anyhow!(
                "cannot flush while inside of a transaction",
            )));
        }
        for (&id, entry) in self.actor_cache.get_mut().iter_mut() {
            if !entry.dirty {
                continue;
            }
            self.hamt
                .apply(Address::new_id(id).to_bytes(), entry.actor.as_ref())
                .or_fatal()?;
            entry.dirty = false;
        }

        let root = match &mut self.hamt {
            ActorHamt::V5(hamt) => hamt.flush(),
            ActorHamt::V6 { hamt, .. } => hamt.flush(),
        }
        .or_fatal()?;

        match self.version {
            StateTreeVersion::V0 => Ok(root),
            _ => {
                let cid = self
                    .info
                    .expect("malformed state tree, version 1+ require info");
                let obj = &StateRoot {
                    version: self.version,
                    actors: root,
                    info: cid,
                };
                let root = self
                    .store()
                    .put_cbor(obj, multihash_codetable::Code::Blake2b256)
                    .or_fatal()?;
                Ok(root)
            }
        }
    }

    /// Consumes this StateTree and returns the Blockstore it owns via the HAMT.
    pub fn into_store(self) -> S {
        match self.hamt {
            ActorHamt::V5(hamt) => hamt.into_store(),
            ActorHamt::V6 { hamt, .. } => hamt.into_store(),
        }
    }

    /// Iterates over each KV in the Hamt and runs a function on the values with cache.
    pub fn for_each<F>(&self, mut f: F) -> anyhow::Result<()>
    where
        F: FnMut(Address, &ActorState) -> anyhow::Result<()>,
    {
        match &self.hamt {
            ActorHamt::V5(hamt) => {
                hamt.for_each(|key, actor| f(Address::from_bytes(&key.0)?, actor))
            }
            ActorHamt::V6 { hamt, manifest } => hamt.for_each(|key, actor| {
                f(
                    Address::from_bytes(&key.0)?,
                    &resolve_actor(manifest, actor)?,
                )
            }),
        }?;
        Ok(())
    }

    /// Iterates over each KV in the Hamt and runs a function on the values without cache.
    pub fn for_each_cacheless<F>(&self, mut f: F) -> anyhow::Result<()>
    where
        F: FnMut(Address, &ActorState) -> anyhow::Result<()>,
    {
        match &self.hamt {
            ActorHamt::V5(hamt) => {
                hamt.for_each_cacheless(|key, actor| f(Address::from_bytes(&key.0)?, actor))
            }
            ActorHamt::V6 { hamt, manifest } => hamt.for_each_cacheless(|key, actor| {
                f(
                    Address::from_bytes(&key.0)?,
                    &resolve_actor(manifest, actor)?,
                )
            }),
        }?;
        Ok(())
    }
}
