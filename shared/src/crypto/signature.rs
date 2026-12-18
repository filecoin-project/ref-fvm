// Copyright 2021-2023 Protocol Labs
// Copyright 2019-2022 ChainSafe Systems
// SPDX-License-Identifier: Apache-2.0, MIT

use std::borrow::Cow;
use std::error;

use fvm_ipld_encoding::repr::*;
use fvm_ipld_encoding::{Error as EncodingError, de, ser, strict_bytes};
use num_derive::FromPrimitive;
use num_traits::FromPrimitive;
use thiserror::Error;

use crate::address::Error as AddressError;

/// BLS signature length in bytes.
pub const BLS_SIG_LEN: usize = 96;
/// BLS Public key length in bytes.
pub const BLS_PUB_LEN: usize = 48;

/// Secp256k1 signature length in bytes.
pub const SECP_SIG_LEN: usize = 65;
/// Secp256k1 Public key length in bytes.
pub const SECP_PUB_LEN: usize = 65;
/// Length of the signature input message hash in bytes (32).
pub const SECP_SIG_MESSAGE_HASH_SIZE: usize = 32;

/// Signature variants for Filecoin signatures.
#[derive(
    Clone, Debug, PartialEq, FromPrimitive, Copy, Eq, Serialize_repr, Deserialize_repr, Hash,
)]
#[repr(u8)]
pub enum SignatureType {
    Secp256k1 = 1,
    BLS = 2,
}

/// A cryptographic signature, represented in bytes, of any key protocol.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Signature {
    pub sig_type: SignatureType,
    pub bytes: Vec<u8>,
}

impl ser::Serialize for Signature {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: ser::Serializer,
    {
        let mut bytes = Vec::with_capacity(self.bytes.len() + 1);
        // Insert signature type byte
        bytes.push(self.sig_type as u8);
        bytes.extend_from_slice(&self.bytes);

        strict_bytes::Serialize::serialize(&bytes, serializer)
    }
}

impl<'de> de::Deserialize<'de> for Signature {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: de::Deserializer<'de>,
    {
        let bytes: Cow<'de, [u8]> = strict_bytes::Deserialize::deserialize(deserializer)?;
        if bytes.is_empty() {
            return Err(de::Error::custom("Cannot deserialize empty bytes"));
        }

        // Remove signature type byte
        let sig_type = SignatureType::from_u8(bytes[0])
            .ok_or_else(|| de::Error::custom("Invalid signature type byte (must be 1 or 2)"))?;

        Ok(Signature {
            bytes: bytes[1..].to_vec(),
            sig_type,
        })
    }
}

impl Signature {
    /// Creates a SECP Signature given the raw bytes.
    pub fn new_secp256k1(bytes: Vec<u8>) -> Self {
        Self {
            sig_type: SignatureType::Secp256k1,
            bytes,
        }
    }

    /// Creates a BLS Signature given the raw bytes.
    pub fn new_bls(bytes: Vec<u8>) -> Self {
        Self {
            sig_type: SignatureType::BLS,
            bytes,
        }
    }

    /// Returns reference to signature bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Returns [SignatureType] for the signature.
    pub fn signature_type(&self) -> SignatureType {
        self.sig_type
    }
}

#[cfg(feature = "arb")]
impl quickcheck::Arbitrary for SignatureType {
    fn arbitrary(g: &mut quickcheck::Gen) -> Self {
        if bool::arbitrary(g) {
            SignatureType::Secp256k1
        } else {
            SignatureType::BLS
        }
    }
}

#[cfg(feature = "arb")]
impl quickcheck::Arbitrary for Signature {
    fn arbitrary(g: &mut quickcheck::Gen) -> Self {
        Self {
            bytes: Vec::arbitrary(g),
            sig_type: SignatureType::arbitrary(g),
        }
    }
}

#[cfg(feature = "crypto")]
impl Signature {
    /// Checks if a signature is valid given data and address.
    pub fn verify(&self, data: &[u8], addr: &crate::address::Address) -> Result<(), String> {
        verify(self.sig_type, &self.bytes, data, addr)
    }
}

#[cfg(feature = "crypto")]
pub fn verify(
    sig_type: SignatureType,
    sig_data: &[u8],
    data: &[u8],
    addr: &crate::address::Address,
) -> Result<(), String> {
    match sig_type {
        SignatureType::BLS => self::ops::verify_bls_sig(sig_data, data, addr),
        SignatureType::Secp256k1 => self::ops::verify_secp256k1_sig(sig_data, data, addr),
    }
}

#[cfg(feature = "crypto")]
pub mod ops {
    use bls_signatures::{
        PublicKey as BlsPubKey, Serialize, Signature as BlsSignature, verify_messages,
    };
    use k256::ecdsa::{RecoveryId, Signature as EcdsaSignature, VerifyingKey};

    use super::{Error, SECP_PUB_LEN, SECP_SIG_LEN, SECP_SIG_MESSAGE_HASH_SIZE};
    use crate::address::{Address, Protocol};

    /// Returns `String` error if a bls signature is invalid.
    pub fn verify_bls_sig(signature: &[u8], data: &[u8], addr: &Address) -> Result<(), String> {
        if addr.protocol() != Protocol::BLS {
            return Err(format!(
                "cannot validate a BLS signature against a {} address",
                addr.protocol()
            ));
        }

        let pub_k = addr.payload_bytes();

        // generate public key object from bytes
        let pk = BlsPubKey::from_bytes(&pub_k).map_err(|e| e.to_string())?;

        // generate signature struct from bytes
        let sig = BlsSignature::from_bytes(signature).map_err(|e| e.to_string())?;

        // BLS verify hash against key
        if verify_messages(&sig, &[data], &[pk]) {
            Ok(())
        } else {
            Err(format!(
                "bls signature verification failed for addr: {}",
                addr
            ))
        }
    }

    /// Verifies an aggregated BLS signature. Returns `Ok(false)` if signature verification fails
    /// and `String` error if arguments are invalid.
    pub fn verify_bls_aggregate(
        aggregate_sig: &[u8; super::BLS_SIG_LEN],
        pub_keys: &[[u8; super::BLS_PUB_LEN]],
        plaintexts: &[&[u8]],
    ) -> Result<bool, String> {
        // If the number of public keys and data does not match, return false;
        let (num_pub_keys, num_plaintexts) = (pub_keys.len(), plaintexts.len());
        if num_pub_keys != num_plaintexts {
            return Err(format!(
                "unequal numbers of public keys ({num_pub_keys}) and plaintexts ({num_plaintexts})",
            ));
        }
        if num_pub_keys == 0 {
            return Ok(true);
        }

        // Deserialize signature bytes into a curve point.
        let sig = BlsSignature::from_bytes(aggregate_sig)
            .map_err(|_| "bls aggregate signature bytes are invalid G2 curve point".to_string())?;

        // Deserialize each public key's bytes into a curve point.
        let pub_keys = pub_keys
            .iter()
            .map(|pub_key| BlsPubKey::from_bytes(pub_key.as_slice()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| "bls public key bytes are invalid G2 curve point".to_string())?;

        Ok(bls_signatures::verify_messages(&sig, plaintexts, &pub_keys))
    }

    /// Returns `String` error if a secp256k1 signature is invalid.
    pub fn verify_secp256k1_sig(
        signature: &[u8],
        data: &[u8],
        addr: &Address,
    ) -> Result<(), String> {
        if addr.protocol() != Protocol::Secp256k1 {
            return Err(format!(
                "cannot validate a secp256k1 signature against a {} address",
                addr.protocol()
            ));
        }

        if signature.len() != SECP_SIG_LEN {
            return Err(format!(
                "Invalid Secp256k1 signature length. Was {}, must be 65",
                signature.len()
            ));
        }

        // blake2b 256 hash
        let hash = blake2b_simd::Params::new()
            .hash_length(32)
            .to_state()
            .update(data)
            .finalize();

        // Ecrecover with hash and signature
        let mut sig = [0u8; SECP_SIG_LEN];
        sig[..].copy_from_slice(signature);
        let rec_addr = ecrecover(hash.as_bytes().try_into().expect("fixed array size"), &sig)
            .map_err(|e| e.to_string())?;

        // check address against recovered address
        if &rec_addr == addr {
            Ok(())
        } else {
            Err("Secp signature verification failed".to_owned())
        }
    }

    /// Return the public key used for signing a message given it's signing bytes hash and signature.
    pub fn recover_secp_public_key(
        hash: &[u8; SECP_SIG_MESSAGE_HASH_SIZE],
        signature: &[u8; SECP_SIG_LEN],
    ) -> Result<[u8; SECP_PUB_LEN], Error> {
        // Extract recovery ID from the last byte
        let mut rec_byte = signature[64];

        // Create signature from the first 64 bytes
        let mut signature = EcdsaSignature::from_slice(&signature[..64])
            .map_err(|e| Error::SigningError(format!("Invalid signature: {}", e)))?;

        // Normalize the signature & recovery byte (required for Ethereum compatibility).
        if let Some(normalized) = signature.normalize_s() {
            signature = normalized;
            rec_byte ^= 1;
        }

        // Extract recovery ID from the last byte
        let recovery_id = RecoveryId::try_from(rec_byte)
            .map_err(|e| Error::InvalidRecovery(format!("Invalid recovery ID: {}", e)))?;

        // Recover the verifying key
        let pk = VerifyingKey::recover_from_prehash(&hash[..], &signature, recovery_id)
            .map_err(|e| Error::InvalidRecovery(format!("Failed to recover key: {}", e)))?;
        Ok(pk
            .to_encoded_point(false)
            .as_bytes()
            .try_into()
            .expect("expected the key to be 65 bytes"))
    }

    /// Return Address for a message given it's signing bytes hash and signature.
    pub fn ecrecover(hash: &[u8; 32], signature: &[u8; SECP_SIG_LEN]) -> Result<Address, Error> {
        // recover public key from a message hash and secp signature.
        let key = recover_secp_public_key(hash, signature)?;
        let addr = Address::new_secp256k1(&key)?;
        Ok(addr)
    }
}

#[cfg(all(test, feature = "crypto"))]
mod tests {
    use bls_signatures::{PrivateKey, Serialize, Signature as BlsSignature};
    use k256::ecdsa::SigningKey;
    use multihash_codetable::Code;
    use multihash_codetable::MultihashDigest;
    use rand::{Rng, RngCore, SeedableRng};
    use rand_chacha::ChaCha8Rng;

    use super::ops::recover_secp_public_key;
    use super::*;
    use crate::Address;
    use crate::crypto::signature::ops::{ecrecover, verify_bls_aggregate};

    #[test]
    fn bls_agg_verify() {
        // The number of signatures in aggregate
        let num_sigs = 10;
        let message_length = num_sigs * 64;

        let rng = &mut ChaCha8Rng::seed_from_u64(11);

        let msg = (0..message_length)
            .map(|_| rng.r#gen())
            .collect::<Vec<u8>>();
        let data: Vec<&[u8]> = (0..num_sigs).map(|x| &msg[x * 64..(x + 1) * 64]).collect();

        let private_keys: Vec<PrivateKey> = (0..num_sigs)
            .map(|_| {
                let mut ikm = [0; 32];
                rng.fill_bytes(&mut ikm);
                PrivateKey::new(ikm)
            })
            .collect();
        let public_keys: Vec<[u8; BLS_PUB_LEN]> = private_keys
            .iter()
            .map(|x| {
                x.public_key()
                    .as_bytes()
                    .try_into()
                    .expect("public key bytes to array conversion should not fail")
            })
            .collect();

        let signatures: Vec<BlsSignature> = (0..num_sigs)
            .map(|x| private_keys[x].sign(data[x]))
            .collect();

        let agg_sig: [u8; BLS_SIG_LEN] = bls_signatures::aggregate(&signatures)
            .expect("bls signature aggregation should not fail")
            .as_bytes()
            .try_into()
            .expect("bls aggregate signature to bytes array should not fail");

        assert!(verify_bls_aggregate(&agg_sig, &public_keys, &data).unwrap());
    }

    #[test]
    fn bls_verify_fixed_vectors() {
        use hex::FromHex;

        // The syscall test actor uses these same signatures over the three ten-byte messages.
        let messages: [&[u8]; 3] = [
            &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9],
            &[10, 11, 12, 13, 14, 15, 16, 17, 18, 19],
            &[20, 21, 22, 23, 24, 25, 26, 27, 28, 29],
        ];
        let keys = [
            "ad9a91bc725565fa81e103cd803da1b9d2129354a00fe972b271738e04dd51d7bc970b57046e17db7d8f7ab0cf7b4292",
            "a6bcfdba8c10c12edaa1031c4670c0fdc3b3a7b5c58213d833bc56b35828a1d774bd9d1d1b3d906fc3dd64576bef19bd",
            "a7f12d4899acc00a7690df78266a8c300e39680043ae94b1cc8a23c95c6cd03c6de209a902a81b498add4d4a67ba75e1",
        ]
        .map(|s| <[u8; BLS_PUB_LEN]>::from_hex(s).unwrap());
        let signature = <[u8; BLS_SIG_LEN]>::from_hex(
            "b1d1c0aed5c7e709f7c9fac10efa8afc9b1b424e0ecca563c09a608ab33c3bbf3ab2e5e02bfd2bfec82575f7cb2d6fc3\
             05bc0e79283b29309d5859c6b15318d2feb94e9fe6691d25a96df7436fc1111f3311f160e0fe6f65811210f2b13d8f40",
        )
        .unwrap();
        let aggregate = <[u8; BLS_SIG_LEN]>::from_hex(
            "a427e0d4b8c1b0810a7f6024653f8505df94fd228b6df4e5f2f75354066009a357fcea34693057269a309622a5352a6c\
             076ae15d930b9c6d6ce21b7ed5c794034d66f8ef296cb19f0e3299312f16fa71fcaadf963361b413e2abf6c5325c2fb6",
        )
        .unwrap();
        let other_signature = <[u8; BLS_SIG_LEN]>::from_hex(
            "9248ef98583b45197718362569dc86832eba62232ea058e1c332872718b20bf12ea6d6c643c83db7336c4573b8967c20\
             15c0ccaefd97316ff63c34935a855a3509094ebb7f1acf2ff0f86d2d6853632d234e12db0d32911a17066720f8bceb6f",
        )
        .unwrap();
        let other_key = <[u8; BLS_PUB_LEN]>::from_hex(
            "9246913a19eb5ed4299d1bc690b29dbfda551751c60254ab08d4fb3e8f2ef13df816a98a101327b3728443822d600184",
        )
        .unwrap();

        let addr = Address::new_bls(&keys[0]).unwrap();
        let other_addr = Address::new_bls(&other_key).unwrap();
        let other_message = b"other message";
        assert_eq!(ops::verify_bls_sig(&signature, messages[0], &addr), Ok(()));
        assert!(ops::verify_bls_sig(&other_signature, messages[0], &addr).is_err());
        assert!(ops::verify_bls_sig(&signature, messages[0], &other_addr).is_err());
        assert!(ops::verify_bls_sig(&signature, other_message, &addr).is_err());

        assert_eq!(verify_bls_aggregate(&aggregate, &keys, &messages), Ok(true));
        assert_eq!(
            verify_bls_aggregate(&other_signature, &keys, &messages),
            Ok(false)
        );
        let other_keys = [other_key, keys[1], keys[2]];
        assert_eq!(
            verify_bls_aggregate(&aggregate, &other_keys, &messages),
            Ok(false)
        );
        let other_messages = [other_message.as_slice(), messages[1], messages[2]];
        assert_eq!(
            verify_bls_aggregate(&aggregate, &keys, &other_messages),
            Ok(false)
        );
    }

    #[test]
    fn recover_pubkey() {
        let rng = &mut ChaCha8Rng::seed_from_u64(8);

        // Create a random signing key
        let signing_key = SigningKey::random(rng);
        let verifying_key = signing_key.verifying_key();

        let hash: [u8; 32] = blake2b_simd::Params::new()
            .hash_length(32)
            .to_state()
            .update(&[42, 43])
            .finalize()
            .as_bytes()
            .try_into()
            .expect("fixed array size");

        // Sign the digest
        let (signature, recovery_id) = signing_key
            .sign_prehash_recoverable(&hash)
            .expect("signing should not fail");

        // Create a 65-byte signature with recovery ID
        let mut sig_bytes = [0u8; 65];
        sig_bytes[..64].copy_from_slice(&signature.to_bytes());
        sig_bytes[64] = recovery_id.to_byte();

        // Recover the key and verify it matches
        let recovered_key = recover_secp_public_key(&hash, &sig_bytes).unwrap();
        let encoded_point = verifying_key.to_encoded_point(false);
        let target_key = encoded_point.as_bytes();
        assert_eq!(target_key, &recovered_key[..]);
    }

    // Tests malleability.
    #[test]
    fn secp_ecrecover_testvector() {
        let hash: [u8; 32] =
            hex::decode("18c547e4f7b0f325ad1e56f57e26c745b09a3e503d86e00e5255ff7f715d3d1c")
                .unwrap()
                .try_into()
                .unwrap();
        let recbyte = 0x1c - 27;
        let r = hex::decode("73b1693892219d736caba55bdb67216e485557ea6b6af75f37096c9aa6a5a75f")
            .unwrap();
        let s = hex::decode("eeb940b1d03b21e36b0e47e79769f095fe2ab855bd91e3a38756b7d75a9c4549")
            .unwrap();
        let expected = hex::decode("a94f5374fce5edbc8e2a8697c15331677e6ebf0b").unwrap();

        let mut sig = [0u8; SECP_SIG_LEN];
        sig[..32].copy_from_slice(&r);
        sig[32..64].copy_from_slice(&s);
        sig[64] = recbyte;

        let recovered = recover_secp_public_key(&hash, &sig).unwrap();
        let hashed = Code::Keccak256.digest(&recovered[1..]);
        assert_eq!(expected, &hashed.digest()[12..]);
    }

    #[test]
    fn secp_ecrecover() {
        let rng = &mut ChaCha8Rng::seed_from_u64(8);

        // Create a random signing key
        let signing_key = SigningKey::random(rng);
        let verifying_key = signing_key.verifying_key();

        // Get the encoded public key and create an address
        let encoded_point = verifying_key.to_encoded_point(false);
        let secp_addr = Address::new_secp256k1(encoded_point.as_bytes()).unwrap();

        let hash: [u8; 32] = blake2b_simd::Params::new()
            .hash_length(32)
            .to_state()
            .update(&[8, 8])
            .finalize()
            .as_bytes()
            .try_into()
            .expect("fixed array size");

        // Sign the digest
        let (signature, recovery_id) = signing_key
            .sign_prehash_recoverable(&hash)
            .expect("signing should not fail");

        // Create a 65-byte signature with recovery ID
        let mut sig_bytes = [0u8; 65];
        sig_bytes[..64].copy_from_slice(&signature.to_bytes());
        sig_bytes[64] = recovery_id.to_byte();

        assert_eq!(ecrecover(&hash, &sig_bytes).unwrap(), secp_addr);
    }
}

/// Crypto error
#[derive(Debug, PartialEq, Eq, Error)]
pub enum Error {
    /// Failed to produce a signature
    #[error("Failed to sign data {0}")]
    SigningError(String),
    /// Unable to perform ecrecover with the given params
    #[error("Could not recover public key from signature: {0}")]
    InvalidRecovery(String),
    /// Provided public key is not understood
    #[error("Invalid generated pub key to create address: {0}")]
    InvalidPubKey(#[from] AddressError),
}

impl From<Box<dyn error::Error>> for Error {
    fn from(err: Box<dyn error::Error>) -> Error {
        // Pass error encountered in signer trait as module error type
        Error::SigningError(err.to_string())
    }
}

impl From<EncodingError> for Error {
    fn from(err: EncodingError) -> Error {
        // Pass error encountered in signer trait as module error type
        Error::SigningError(err.to_string())
    }
}
