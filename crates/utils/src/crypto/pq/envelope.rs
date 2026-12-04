//! 后量子信封加解密：ML-KEM-768 封装 + BLAKE3 密钥派生 + AES-256-GCM 认证加密。

use super::kem::{
    MlKem768Ciphertext, MlKem768DecapsulationKey, MlKem768EncapsulationKey,
    ML_KEM_768_CIPHERTEXT_BYTES,
};
use crate::crypto::{
    aes256_gcm_decrypt, aes256_gcm_encrypt, fill_random_bytes, CipherError, AES256_KEY_BYTES,
    AES_GCM_NONCE_BYTES,
};
use zeroize::Zeroizing;

/// 后量子信封格式版本号（v1：`version(1B) || kem_ct(1088B) || nonce(12B) || aead_ct_with_tag`）。
pub const PQ_ENVELOPE_VERSION_V1: u8 = 1;

const PQ_ENVELOPE_KDF_CONTEXT: &str = "kxed-utils pq-envelope v1 ml-kem-768 aes-256-gcm";
const AES_GCM_TAG_BYTES: usize = 16;
const PQ_ENVELOPE_HEADER_BYTES: usize = 1 + ML_KEM_768_CIPHERTEXT_BYTES + AES_GCM_NONCE_BYTES;
const PQ_ENVELOPE_MIN_BYTES: usize = PQ_ENVELOPE_HEADER_BYTES + AES_GCM_TAG_BYTES;

/// 使用接收方 ML-KEM-768 封装公钥执行一键后量子信封加密，返回带版本号与随机 Nonce 的认证密文。
pub fn pq_seal(
    encap_key: &MlKem768EncapsulationKey,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let (kem_ciphertext, shared_secret) = encap_key.encapsulate()?;
    let kem_bytes = kem_ciphertext.to_bytes();
    let mut nonce = [0u8; AES_GCM_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;

    let symmetric_key = derive_envelope_key(shared_secret.as_bytes(), &kem_bytes, &nonce);
    let mut header = [0u8; PQ_ENVELOPE_HEADER_BYTES];
    header[0] = PQ_ENVELOPE_VERSION_V1;
    header[1..1 + ML_KEM_768_CIPHERTEXT_BYTES].copy_from_slice(&kem_bytes);
    header[1 + ML_KEM_768_CIPHERTEXT_BYTES..].copy_from_slice(&nonce);

    let bound_aad = build_bound_aad(&header, aad);
    let aead_ciphertext =
        aes256_gcm_encrypt(symmetric_key.as_slice(), &nonce, plaintext, &bound_aad)?;

    let mut envelope = Vec::with_capacity(PQ_ENVELOPE_HEADER_BYTES + aead_ciphertext.len());
    envelope.extend_from_slice(&header);
    envelope.extend_from_slice(&aead_ciphertext);
    Ok(envelope)
}

/// 使用接收方 ML-KEM-768 解封私钥解开 [`pq_seal`] 生成的后量子信封，任何篡改均返回错误。
pub fn pq_open(
    decap_key: &MlKem768DecapsulationKey,
    aad: &[u8],
    envelope: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if envelope.len() < PQ_ENVELOPE_MIN_BYTES {
        return Err(CipherError::CiphertextTooShort);
    }
    let (header, aead_ciphertext) = envelope.split_at(PQ_ENVELOPE_HEADER_BYTES);
    if header[0] != PQ_ENVELOPE_VERSION_V1 {
        return Err(CipherError::DecryptFailed);
    }
    let kem_slice = &header[1..1 + ML_KEM_768_CIPHERTEXT_BYTES];
    let nonce = &header[1 + ML_KEM_768_CIPHERTEXT_BYTES..];

    let kem_ciphertext =
        MlKem768Ciphertext::from_bytes(kem_slice).map_err(|_| CipherError::DecryptFailed)?;
    let shared_secret = decap_key.decapsulate(&kem_ciphertext)?;
    let symmetric_key = derive_envelope_key(shared_secret.as_bytes(), kem_slice, nonce);
    let bound_aad = build_bound_aad(header, aad);
    aes256_gcm_decrypt(symmetric_key.as_slice(), nonce, aead_ciphertext, &bound_aad)
}

fn derive_envelope_key(
    shared_secret: &[u8],
    kem_ciphertext: &[u8],
    nonce: &[u8],
) -> Zeroizing<[u8; AES256_KEY_BYTES]> {
    let mut hasher = blake3::Hasher::new_derive_key(PQ_ENVELOPE_KDF_CONTEXT);
    hasher.update(shared_secret);
    hasher.update(kem_ciphertext);
    hasher.update(nonce);
    Zeroizing::new(*hasher.finalize().as_bytes())
}

fn build_bound_aad(header: &[u8], caller_aad: &[u8]) -> Vec<u8> {
    let mut bound = Vec::with_capacity(header.len() + caller_aad.len());
    bound.extend_from_slice(header);
    bound.extend_from_slice(caller_aad);
    bound
}
