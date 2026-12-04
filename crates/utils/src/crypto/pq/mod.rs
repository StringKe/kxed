//! 纯 Rust 后量子密码原语（`crypto-pq` feature）：NIST FIPS 203 ML-KEM-768、FIPS 204 ML-DSA-65 与一键信封加解密。

mod dsa;
mod envelope;
mod kem;

pub use dsa::{
    MlDsa65KeyPair, MlDsa65Signature, MlDsa65VerifyingKey, ML_DSA_65_SIGNATURE_BYTES,
    ML_DSA_65_SIGNING_KEY_BYTES, ML_DSA_65_VERIFYING_KEY_BYTES, ML_DSA_MAX_CONTEXT_BYTES,
};
pub use envelope::{pq_open, pq_seal, PQ_ENVELOPE_VERSION_V1};
pub use kem::{
    MlKem768Ciphertext, MlKem768DecapsulationKey, MlKem768EncapsulationKey, MlKem768KeyPair,
    MlKem768SharedSecret, ML_KEM_768_CIPHERTEXT_BYTES, ML_KEM_768_DECAP_KEY_BYTES,
    ML_KEM_768_ENCAP_KEY_BYTES, ML_KEM_768_SHARED_SECRET_BYTES,
};
