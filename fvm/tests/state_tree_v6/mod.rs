// Copyright 2021-2023 Protocol Labs
// SPDX-License-Identifier: Apache-2.0, MIT

use anyhow::Result;
use cid::Cid;
use fvm::machine::Manifest;
use fvm::state_tree::StateTree;
use fvm_ipld_blockstore::{Block, Blockstore, MemoryBlockstore};
use fvm_ipld_encoding::CborStore;
use fvm_ipld_hamt::Hamt;
use fvm_shared::address::Address;
use fvm_shared::econ::TokenAmount;
use fvm_shared::state::{ActorState, ActorStateV6, ActorTypes, StateRoot, StateTreeVersion};
use fvm_shared::{HAMT_BIT_WIDTH, IPLD_RAW};
use multihash_codetable::Code::Blake2b256;

#[cfg(feature = "nv30-dev")]
mod actor_creation;

const MINER_ID: u64 = 100;

fn put_actors(store: &MemoryBlockstore, type_name: &str) -> Result<Cid> {
    let mut actors = Hamt::<_, ActorStateV6>::new_with_bit_width(store, HAMT_BIT_WIDTH);
    let system = ActorStateV6 {
        type_name: "system".to_owned(),
        state: store.put_cbor(&[(); 0], Blake2b256)?,
        sequence: 0,
        balance: TokenAmount::from_atto(0),
        delegated_address: None,
    };
    actors.set(Address::new_id(0).to_bytes().into(), system.clone())?;
    actors.set(
        Address::new_id(MINER_ID).to_bytes().into(),
        ActorStateV6 {
            type_name: type_name.to_owned(),
            sequence: 12,
            balance: TokenAmount::from_atto(17),
            ..system
        },
    )?;
    Ok(actors.flush()?)
}

fn put_miner_manifest(store: &MemoryBlockstore, wasm: &str) -> Result<(Cid, Cid)> {
    let code = store.put(Blake2b256, &Block::new(IPLD_RAW, wat::parse_str(wasm)?))?;
    let mut entries = Manifest::DUMMY_CODES.to_vec();
    entries.push(("storageminer", code));
    let data = store.put_cbor(&entries, Blake2b256)?;
    Ok((store.put_cbor(&(1u32, data), Blake2b256)?, code))
}

fn put_root(store: &MemoryBlockstore, actors: Cid, manifest: Cid) -> Result<Cid> {
    let info = store.put_cbor(
        &ActorTypes {
            actors_version: 20,
            manifest,
        },
        Blake2b256,
    )?;
    store.put_cbor(
        &StateRoot {
            version: StateTreeVersion::V6,
            actors,
            info,
        },
        Blake2b256,
    )
}

#[cfg(feature = "nv30-dev")]
fn miner_manifest_returning(store: &MemoryBlockstore, value: u8) -> Result<(Cid, Cid)> {
    let wasm = format!(
        r#"(module
            (import "ipld" "block_create" (func $create (param i32 i64 i32 i32) (result i32)))
            (memory (export "memory") 1)
            (func (export "invoke") (param i32) (result i32)
                ;; Return the byte at offset 4. The syscall writes its block ID at offset 0.
                (i32.store8 (i32.const 4) (i32.const {value}))
                (if (call $create (i32.const 0) (i64.const {IPLD_RAW}) (i32.const 4) (i32.const 1))
                    (then unreachable))
                (i32.load (i32.const 0))))"#
    );
    put_miner_manifest(store, &wasm)
}

// A code-only upgrade can leave the actor records identical. Replaying the earlier root
// on the same engine must execute its miner Wasm even after the later code has run.
#[cfg(feature = "nv30-dev")]
#[test]
fn machine_resolves_actors_through_its_own_root() -> Result<()> {
    use crate::dummy::DummyExterns;
    use fvm::call_manager::DefaultCallManager;
    use fvm::engine::EnginePool;
    use fvm::executor::{ApplyKind, DefaultExecutor, Executor};
    use fvm::kernel::filecoin::DefaultFilecoinKernel;
    use fvm::machine::{DefaultMachine, Machine, NetworkConfig};
    use fvm_shared::message::Message;
    use fvm_shared::version::NetworkVersion;

    let store = MemoryBlockstore::default();
    let actors = put_actors(&store, "storageminer")?;
    let (first_manifest, first_code) = miner_manifest_returning(&store, 1)?;
    let (second_manifest, second_code) = miner_manifest_returning(&store, 2)?;
    let first_root = put_root(&store, actors, first_manifest)?;
    let second_root = put_root(&store, actors, second_manifest)?;
    let network = NetworkConfig::new(NetworkVersion::V30);
    let pool = EnginePool::new((&network).into())?;
    let message = Message {
        version: 0,
        from: Address::new_id(0),
        to: Address::new_id(MINER_ID),
        sequence: 0,
        value: TokenAmount::default(),
        method_num: 2,
        params: Default::default(),
        gas_limit: 10_000_000_000,
        gas_fee_cap: TokenAmount::default(),
        gas_premium: TokenAmount::default(),
    };

    for (root, code, expected) in [
        (first_root, first_code, 1),
        (second_root, second_code, 2),
        (first_root, first_code, 1),
    ] {
        let machine =
            DefaultMachine::new(&network.for_epoch(0, 0, root), store.clone(), DummyExterns)?;
        assert_eq!(
            machine.state_tree().get_actor(MINER_ID)?.unwrap().code,
            code
        );
        assert_eq!(
            machine.builtin_actors().code_by_name("storageminer"),
            Some(&code)
        );
        let mut executor = DefaultExecutor::<DefaultFilecoinKernel<DefaultCallManager<_>>>::new(
            pool.clone(),
            machine,
        )?;
        let result = executor.execute_message(message.clone(), ApplyKind::Implicit, 0)?;
        assert!(
            result.msg_receipt.exit_code.is_success(),
            "{:?}",
            result.failure_info
        );
        assert_eq!(result.msg_receipt.return_data.bytes(), &[expected]);
    }

    Ok(())
}

// Replacing the miner's code would change replay. Adding a type would let Init create
// an actor the state root cannot resolve.
#[cfg(feature = "nv30-dev")]
#[test]
#[expect(deprecated, reason = "tests matching and mismatched host overrides")]
fn v6_host_manifest_must_match_the_state_root() -> Result<()> {
    use crate::dummy::DummyExterns;
    use fvm::machine::{DefaultMachine, Machine, NetworkConfig};
    use fvm_shared::version::NetworkVersion;

    let store = MemoryBlockstore::default();
    let actors = put_actors(&store, "storageminer")?;
    let (manifest, miner_code) = put_miner_manifest(&store, "(module)")?;
    let (changed_miner, other_code) = put_miner_manifest(&store, "(module (func))")?;
    let root = put_root(&store, actors, manifest)?;

    let mut entries = Manifest::DUMMY_CODES.to_vec();
    entries.extend([("storageminer", miner_code), ("custom", other_code)]);
    let data = store.put_cbor(&entries, Blake2b256)?;
    let extra_type = store.put_cbor(&(1u32, data), Blake2b256)?;

    let mut network = NetworkConfig::new(NetworkVersion::V30);
    let context = network.override_actors(manifest).for_epoch(0, 0, root);
    let machine = DefaultMachine::new(&context, store.clone(), DummyExterns)?;
    let miner_type = Manifest::DUMMY_CODES.len() as u32 + 1;
    assert_eq!(
        machine.builtin_actors().code_by_id(miner_type),
        Some(&miner_code)
    );

    for supplied in [changed_miner, extra_type] {
        let context = network.override_actors(supplied).for_epoch(0, 0, root);
        let error = DefaultMachine::new(&context, store.clone(), DummyExterns)
            .err()
            .expect("machine started with a different manifest")
            .to_string();
        assert!(error.contains(&manifest.to_string()), "{error}");
        assert!(error.contains(&supplied.to_string()), "{error}");
    }
    Ok(())
}

// A valid host manifest cannot rescue a state root that links an unsupported manifest version.
#[cfg(feature = "nv30-dev")]
#[test]
fn v6_rejects_an_invalid_root_manifest_even_with_a_valid_override() -> Result<()> {
    use crate::dummy::DummyExterns;
    use fvm::machine::{DefaultMachine, NetworkConfig};
    use fvm_shared::version::NetworkVersion;

    let store = MemoryBlockstore::default();
    let actors = put_actors(&store, "storageminer")?;
    let (valid, _) = put_miner_manifest(&store, "(module)")?;
    let (_, data): (u32, Cid) = store.get_cbor(&valid)?.unwrap();
    let invalid = store.put_cbor(&(2u32, data), Blake2b256)?;

    let root = put_root(&store, actors, invalid)?;
    #[expect(deprecated, reason = "tests an override on an invalid root")]
    let context = NetworkConfig::new(NetworkVersion::V30)
        .override_actors(valid)
        .for_epoch(0, 0, root);
    let error = DefaultMachine::new(&context, store, DummyExterns)
        .err()
        .expect("the root manifest uses an unsupported version");
    assert!(
        format!("{error:#}").contains("unsupported manifest version 2"),
        "{error:#}"
    );
    Ok(())
}

// A V6 machine must reject an unsupported hash on either manifest link even when both blocks exist.
#[cfg(feature = "nv30-dev")]
#[test]
fn v6_rejects_unsupported_manifest_hashes_at_startup() -> Result<()> {
    use crate::dummy::DummyExterns;
    use fvm::machine::{DefaultMachine, NetworkConfig};
    use fvm_ipld_encoding::{DAG_CBOR, to_vec};
    use fvm_shared::version::NetworkVersion;
    use multihash_codetable::Code::Sha2_256;

    let store = MemoryBlockstore::default();
    let actors = Hamt::<_, ActorStateV6>::new_with_bit_width(&store, HAMT_BIT_WIDTH).flush()?;
    let network = NetworkConfig::new(NetworkVersion::V30);
    let entries_block = Block::new(DAG_CBOR, to_vec(&Manifest::DUMMY_CODES)?);
    let entries = store.put(Blake2b256, &entries_block)?;
    let sha_entries = store.put(Sha2_256, &entries_block)?;
    let short_entries = Cid::new_v1(entries.codec(), entries.hash().truncate(31));
    store.put_keyed(&short_entries, entries_block.as_ref())?;

    for (root_hash, data, rejected_link) in [
        (Sha2_256, entries, "manifest root"),
        (Blake2b256, sha_entries, "manifest entries"),
        (Blake2b256, short_entries, "manifest entries"),
    ] {
        let manifest = store.put_cbor(&(1u32, data), root_hash)?;
        let root = put_root(&store, actors, manifest)?;
        let context = network.for_epoch(0, 0, root);
        let error = DefaultMachine::new(&context, store.clone(), DummyExterns)
            .err()
            .expect("V6 machine accepted an unsupported manifest hash");
        let message = format!("{error:#}");
        assert!(
            message.contains(rejected_link) && message.contains("expected 32-byte BLAKE2b-256"),
            "{message}"
        );
    }
    Ok(())
}

#[test]
fn empty_v6_tree_commits_the_supplied_actor_types() -> Result<()> {
    let store = MemoryBlockstore::default();
    let (manifest, _) = put_miner_manifest(&store, "(module)")?;
    let bundle = ActorTypes {
        actors_version: 20,
        manifest,
    };
    // Even before genesis populates the actors HAMT, the root must identify its bundle.
    let mut tree = StateTree::new_v6(&store, &bundle)?;
    let empty = Hamt::<_, ActorStateV6>::new_with_bit_width(&store, HAMT_BIT_WIDTH).flush()?;
    assert_eq!(tree.flush()?, put_root(&store, empty, manifest)?);
    Ok(())
}

#[test]
fn updates_store_names_and_reopen_with_resolved_codes() -> Result<()> {
    let store = MemoryBlockstore::default();
    let actors = put_actors(&store, "storageminer")?;
    let (manifest, miner_code) = put_miner_manifest(&store, "(module)")?;
    let root = put_root(&store, actors, manifest)?;
    let mut tree = StateTree::new_from_root(&store, &root)?;
    let mut actor = tree.get_actor(MINER_ID)?.unwrap();
    assert_eq!(actor.code, miner_code);
    actor.code = *Manifest::dummy().get_ethaccount_code();
    actor.delegated_address = Some(Address::new_delegated(10, &[5; 20])?);
    tree.set_actor(MINER_ID, actor.clone());
    let changed = tree.flush()?;

    // Inspect the on-chain record independently: changing code in memory must write
    // the matching type name while keeping the other fields in their V6 positions.
    let new_root: StateRoot = store.get_cbor(&changed)?.unwrap();
    let old_root: StateRoot = store.get_cbor(&root)?.unwrap();
    assert_eq!(new_root.info, old_root.info);
    let stored =
        Hamt::<_, ActorStateV6>::load_with_bit_width(&new_root.actors, &store, HAMT_BIT_WIDTH)?;
    assert_eq!(
        stored.get(&Address::new_id(MINER_ID).to_bytes())?.unwrap(),
        &ActorStateV6 {
            type_name: "ethaccount".to_owned(),
            state: actor.state,
            sequence: 12,
            balance: TokenAmount::from_atto(17),
            delegated_address: actor.delegated_address,
        }
    );
    let mut reopened = StateTree::new_from_root(&store, &changed)?;
    assert_eq!(reopened.get_actor(MINER_ID)?, Some(actor.clone()));
    let miner = Address::new_id(MINER_ID);
    let mut visited = Vec::new();
    let mut collect_miner = |address, state: &ActorState| {
        if address == miner {
            visited.push(state.clone());
        }
        Ok(())
    };
    reopened.for_each(&mut collect_miner)?;
    reopened.for_each_cacheless(collect_miner)?;
    assert_eq!(visited, [actor.clone(), actor]);

    reopened.delete_actor(MINER_ID);
    let deleted = reopened.flush()?;
    let reopened = StateTree::new_from_root(&store, &deleted)?;
    assert_eq!(reopened.get_actor(MINER_ID)?, None);
    Ok(())
}

#[test]
fn unknown_names_and_code_cids_are_state_errors() -> Result<()> {
    let store = MemoryBlockstore::default();
    let actors = put_actors(&store, "absent")?;
    let (manifest, _) = put_miner_manifest(&store, "(module)")?;
    let root = put_root(&store, actors, manifest)?;
    let mut tree = StateTree::new_from_root(&store, &root)?;
    assert!(tree.get_actor(MINER_ID).unwrap_err().is_fatal());
    assert!(tree.for_each(|_, _| Ok(())).is_err());
    assert!(tree.for_each_cacheless(|_, _| Ok(())).is_err());

    // A failed flush must keep the actor dirty. Retrying with the same unknown code
    // must still fail until the caller repairs or removes the invalid actor.
    let mut actor = tree.get_actor(0)?.unwrap();
    actor.code = root;
    tree.set_actor(MINER_ID, actor);
    assert!(tree.flush().unwrap_err().is_fatal());
    assert!(tree.flush().unwrap_err().is_fatal());
    tree.delete_actor(MINER_ID);
    let repaired = tree.flush()?;
    assert_eq!(
        StateTree::new_from_root(&store, &repaired)?.get_actor(MINER_ID)?,
        None
    );
    Ok(())
}

// A V5 record left in a V6 tree has a code CID where V6 requires a name.
// These four IDs share a HAMT bucket, so the root opens and get_actor decodes the bad leaf.
#[test]
fn v6_actor_lookup_rejects_a_code_cid_in_the_type_field() -> Result<()> {
    let store = MemoryBlockstore::default();
    let (manifest, code) = put_miner_manifest(&store, "(module)")?;
    let mut actors = Hamt::<_, ActorState>::new_with_bit_width(&store, HAMT_BIT_WIDTH);
    let mut actor = ActorState::new_empty(code, None);
    actor.state = store.put_cbor(&[(); 0], Blake2b256)?;
    for id in [MINER_ID, 149, 194, 302] {
        actors.set(Address::new_id(id).to_bytes().into(), actor.clone())?;
    }
    let root = put_root(&store, actors.flush()?, manifest)?;
    let tree = StateTree::new_from_root(&store, &root)?;

    let error = tree.get_actor(MINER_ID).unwrap_err();
    let fvm::kernel::ExecutionError::Fatal(cause) = error else {
        panic!("expected fatal actor decoding error, got {error}");
    };
    assert!(format!("{cause:#}").contains("string"), "{cause:#}");
    Ok(())
}
