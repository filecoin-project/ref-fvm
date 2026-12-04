// Copyright 2021-2023 Protocol Labs
// SPDX-License-Identifier: Apache-2.0, MIT

use fvm_ipld_encoding::{from_slice, to_vec};
use fvm_shared::EMPTY_ARR_CID;
use fvm_shared::address::Address;
use fvm_shared::bigint::BigInt;
use fvm_shared::econ::TokenAmount;
use fvm_shared::state::{ActorState, ActorStateV6, ActorTypes, StateRoot, StateTreeVersion};

// Rust and Lotus must produce identical bytes for the same actor. A Rust-only
// round trip could still pass if the encoder and decoder both swapped two fields.
#[test]
fn actor_v6_matches_wire_fixtures() {
    for row in include_str!("fixtures/actor_v6.csv").lines().skip(1) {
        let [name, head, nonce, balance, address, cbor]: [&str; 6] =
            row.split(',').collect::<Vec<_>>().try_into().unwrap();
        let actor = ActorStateV6 {
            type_name: name.to_owned(),
            state: head.parse().unwrap(),
            sequence: nonce.parse().unwrap(),
            balance: TokenAmount::from_atto(balance.parse::<BigInt>().unwrap()),
            delegated_address: if address.is_empty() {
                None
            } else {
                Some(Address::from_bytes(&hex::decode(address).unwrap()).unwrap())
            },
        };
        let expected = hex::decode(cbor).unwrap();
        assert_eq!(to_vec(&actor).unwrap(), expected, "{name}");
        // V5 expects a code CID in the first slot and must reject a V6 type name there.
        assert!(from_slice::<ActorState>(&expected).is_err(), "{name}");
        assert_eq!(
            from_slice::<ActorStateV6>(&expected).unwrap(),
            actor,
            "{name}"
        );
    }
}

// A V6 actor must be a five-element CBOR array starting with definite-length text.
// Even an actor without a delegated address must carry a null in the fifth slot.
#[test]
fn actor_v6_rejects_invalid_wire_fixtures() {
    for row in include_str!("fixtures/actor_v6_invalid.csv")
        .lines()
        .skip(1)
    {
        let (case, cbor) = row.split_once(',').unwrap();
        let bytes = hex::decode(cbor).unwrap();
        assert!(from_slice::<ActorStateV6>(&bytes).is_err(), "{case}");
    }
}

// State readers expect the actors version first and the bundle manifest link second.
#[test]
fn v6_root_and_actor_types_encode_as_tuples() {
    let types = ActorTypes {
        actors_version: 20,
        manifest: EMPTY_ARR_CID,
    };
    let expected = to_vec(&(20u64, types.manifest)).unwrap();
    assert_eq!(to_vec(&types).unwrap(), expected);
    assert_eq!(from_slice::<ActorTypes>(&expected).unwrap(), types);

    // The root stores the actors HAMT link before the ActorTypes link. Using distinct
    // CIDs makes a swap visible in the encoded bytes.
    let root = StateRoot {
        version: StateTreeVersion::V6,
        actors: EMPTY_ARR_CID,
        info: "bafy2bzaceahz6ehsqkbxemzgsdztlte7ygapdcekhmvpustze4ne2nbfdzi2e"
            .parse()
            .unwrap(),
    };
    let expected = to_vec(&(6u64, root.actors, root.info)).unwrap();
    assert_eq!(to_vec(&root).unwrap(), expected);
    let decoded: StateRoot = from_slice(&expected).unwrap();
    assert_eq!(decoded.version, StateTreeVersion::V6);
    assert_eq!(decoded.actors, root.actors);
    assert_eq!(decoded.info, root.info);
}
