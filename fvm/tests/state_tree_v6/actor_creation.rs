// Copyright 2021-2023 Protocol Labs
// SPDX-License-Identifier: Apache-2.0, MIT

use super::*;
use crate::dummy::DummyExterns;
use fvm::call_manager::{CallManager, DefaultCallManager};
use fvm::engine::EnginePool;
use fvm::executor::{ApplyKind, DefaultExecutor, Executor};
use fvm::init_actor::{self, INIT_ACTOR_ID};
use fvm::kernel::filecoin::DefaultFilecoinKernel;
use fvm::kernel::{ActorOps, BlockRegistry};
use fvm::machine::{DefaultMachine, Machine, NetworkConfig};
use fvm::{DefaultKernel, Kernel};
use fvm_shared::ActorID;
use fvm_shared::METHOD_SEND;
use fvm_shared::message::Message;
use fvm_shared::version::NetworkVersion;

fn placeholder_root(store: &MemoryBlockstore, delegated: Address) -> Result<(Cid, ActorID)> {
    let codes = Manifest::dummy();
    let evm_code = store.put(
        Blake2b256,
        &Block::new(IPLD_RAW, wat::parse_str("(module)")?),
    )?;
    let mut entries = Manifest::DUMMY_CODES.to_vec();
    entries.push(("evm", evm_code));
    let entries = store.put_cbor(&entries, Blake2b256)?;
    let manifest = store.put_cbor(&(1u32, entries), Blake2b256)?;
    let mut tree = StateTree::new_v6(
        store,
        &ActorTypes {
            actors_version: 20,
            manifest,
        },
    )?;
    let mut init = ActorState::new_empty(*codes.get_init_code(), None);
    init.state = store.put_cbor(&init_actor::State::new_test(store), Blake2b256)?;
    tree.set_actor(INIT_ACTOR_ID, init);
    let id = tree.register_new_address(&delegated)?;
    let mut placeholder = ActorState::new_empty(*codes.get_placeholder_code(), Some(delegated));
    placeholder.balance = TokenAmount::from_atto(17);
    tree.set_actor(id, placeholder);
    Ok((tree.flush()?, id))
}

// Read the V6 tuple from the flushed HAMT so a change only in the actor cache cannot pass.
fn stored_actor(store: &impl Blockstore, root: Cid, id: ActorID) -> Result<ActorStateV6> {
    let root: StateRoot = store.get_cbor(&root)?.unwrap();
    let actors = Hamt::<_, ActorStateV6>::load_with_bit_width(&root.actors, store, HAMT_BIT_WIDTH)?;
    Ok(actors
        .get(&Address::new_id(id).to_bytes())?
        .unwrap()
        .clone())
}

// After a placeholder sends its first message, the V6 tree must store ethaccount at the
// sender's original ID, with the same delegated address and the nonce advanced to one.
#[test]
fn first_message_from_placeholder_persists_ethaccount() -> Result<()> {
    let store = MemoryBlockstore::default();
    let sender = Address::new_delegated(10, &[0x11; 20])?;
    let (root, sender_id) = placeholder_root(&store, sender)?;

    let network = NetworkConfig::new(NetworkVersion::V30);
    let machine = DefaultMachine::new(&network.for_epoch(0, 0, root), store, DummyExterns)?;
    let pool = EnginePool::new((&network).into())?;
    let mut executor =
        DefaultExecutor::<DefaultFilecoinKernel<DefaultCallManager<_>>>::new(pool, machine)?;
    let msg = Message {
        version: 0,
        from: sender,
        to: Address::new_id(INIT_ACTOR_ID),
        sequence: 0,
        value: TokenAmount::default(),
        method_num: METHOD_SEND,
        params: Default::default(),
        gas_limit: 1_000_000_000,
        gas_fee_cap: TokenAmount::default(),
        gas_premium: TokenAmount::default(),
    };
    let msg_len = fvm_ipld_encoding::to_vec(&msg)?.len();
    let result = executor.execute_message(msg, ApplyKind::Explicit, msg_len)?;
    assert!(
        result.msg_receipt.exit_code.is_success(),
        "{:?}",
        result.failure_info
    );

    let root = executor.flush()?;
    let actor = stored_actor(executor.blockstore(), root, sender_id)?;
    assert_eq!(actor.type_name, "ethaccount");
    assert_eq!(actor.sequence, 1);
    assert_eq!(actor.delegated_address, Some(sender));
    Ok(())
}

type TestMachine = DefaultMachine<MemoryBlockstore, DummyExterns>;

fn init_kernel(
    store: &MemoryBlockstore,
    root: Cid,
    network: &NetworkConfig,
) -> Result<DefaultKernel<DefaultCallManager<TestMachine>>> {
    let machine = DefaultMachine::new(&network.for_epoch(0, 0, root), store.clone(), DummyExterns)?;
    let pool = EnginePool::new(network.into())?;
    let manager = DefaultCallManager::new(
        machine,
        pool.acquire(),
        10_000_000_000,
        0,
        Address::new_id(0),
        Some(INIT_ACTOR_ID),
        Address::new_id(INIT_ACTOR_ID),
        0,
        TokenAmount::default(),
    );
    Ok(DefaultKernel::new(
        manager,
        BlockRegistry::default(),
        0,
        INIT_ACTOR_ID,
        0,
        TokenAmount::default(),
        false,
    ))
}

// A delegated address can hold funds before a contract is deployed there. When Init
// promotes that placeholder, only its stored type may change. The funds stay at the same ID.
#[test]
fn init_promotes_existing_placeholder_to_evm() -> Result<()> {
    let store = MemoryBlockstore::default();
    let delegated = Address::new_delegated(10, &[0x22; 20])?;
    let (root, id) = placeholder_root(&store, delegated)?;
    let before = stored_actor(&store, root, id)?;
    assert_eq!(before.type_name, "placeholder");

    let mut init = init_kernel(&store, root, &NetworkConfig::new(NetworkVersion::V30))?;
    let code = *init.machine().builtin_actors().code_by_name("evm").unwrap();
    init.create_actor(code, id, Some(delegated))?;
    let root = init.call_manager.machine_mut().flush()?;
    let after = stored_actor(init.machine().blockstore(), root, id)?;
    assert_eq!(
        after,
        ActorStateV6 {
            type_name: "evm".to_owned(),
            ..before
        }
    );
    Ok(())
}

// Checking the ID before the V6 root's manifest would return Forbidden for an occupied
// ID. An unknown code must return IllegalArgument for either ID. V5 accepts it directly.
#[test]
fn create_actor_checks_the_v6_manifest_before_the_target_id() -> Result<()> {
    let store = MemoryBlockstore::default();
    let (_, unknown_code) = put_miner_manifest(&store, "(module)")?;
    let (manifest, miner_code) = put_miner_manifest(&store, "(module (func))")?;
    let actors = put_actors(&store, "storageminer")?;
    let v6_root = put_root(&store, actors, manifest)?;
    let v5_root = StateTree::new(&store, StateTreeVersion::V5)?.flush()?;
    let mut network = NetworkConfig::new(NetworkVersion::V30);
    let free_id = MINER_ID + 1;
    {
        let mut init = init_kernel(&store, v6_root, &network)?;
        for target in [free_id, MINER_ID] {
            crate::expect_syscall_err!(
                IllegalArgument,
                init.create_actor(unknown_code, target, None)
            );
        }
        init.create_actor(miner_code, free_id, None)?;
        assert_eq!(init.get_actor_code_cid(free_id)?, miner_code);
    }

    #[expect(deprecated, reason = "the empty V5 tree has no system actor")]
    network.override_actors(manifest);
    let mut init = init_kernel(&store, v5_root, &network)?;
    init.create_actor(unknown_code, free_id, None)?;
    assert_eq!(init.get_actor_code_cid(free_id)?, unknown_code);
    Ok(())
}
