//! 现代 AEAD 认证加密扩展：AES-128-GCM、ChaCha20-Poly1305 与 192-bit 扩展 Nonce 的 XChaCha20-Poly1305。

use super::{fill_random_bytes, CipherError, AES128_KEY_BYTES, AES_GCM_NONCE_BYTES};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes128Gcm, Nonce as AesNonce};
use chacha20poly1305::{ChaCha20Poly1305, Nonce as ChaChaNonce, XChaCha20Poly1305, XNonce};

/// ChaCha20-Poly1305 / XChaCha20-Poly1305 密钥字节长度（256 位）。
pub const CHACHA20_KEY_BYTES: usize = 32;
/// ChaCha20-Poly1305 标准 Nonce 字节长度（96 位）。
pub const CHACHA20_NONCE_BYTES: usize = 12;
/// XChaCha20-Poly1305 扩展 Nonce 字节长度（192 位，适合随机 Nonce 场景）。
pub const XCHACHA20_NONCE_BYTES: usize = 24;
const AEAD_TAG_BYTES: usize = 16;

/// 使用 16 字节密钥与 12 字节唯一 Nonce 执行 AES-128-GCM 认证加密（支持 AAD）。
pub fn aes128_gcm_encrypt(
    key: &[u8],
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    check_key_len(key, AES128_KEY_BYTES)?;
    let nonce_arr = expect_nonce::<AES_GCM_NONCE_BYTES>(nonce)?;
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| CipherError::EncryptFailed)?;
    cipher
        .encrypt(
            &AesNonce::from(nonce_arr),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CipherError::EncryptFailed)
}

/// 使用 16 字节密钥与 12 字节 Nonce 执行 AES-128-GCM 认证解密。
pub fn aes128_gcm_decrypt(
    key: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    check_key_len(key, AES128_KEY_BYTES)?;
    let nonce_arr = expect_nonce::<AES_GCM_NONCE_BYTES>(nonce)?;
    let cipher = Aes128Gcm::new_from_slice(key).map_err(|_| CipherError::DecryptFailed)?;
    cipher
        .decrypt(
            &AesNonce::from(nonce_arr),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CipherError::DecryptFailed)
}

/// 自动生成 12 字节随机 Nonce 并输出 `nonce || ciphertext_with_tag` 的 AES-128-GCM 封装密文。
pub fn aes128_gcm_seal(key: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, CipherError> {
    let mut nonce = [0u8; AES_GCM_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;
    let ciphertext = aes128_gcm_encrypt(key, &nonce, plaintext, aad)?;
    Ok(concat_nonce_and_ct(&nonce, &ciphertext))
}

/// 解开由 [`aes128_gcm_seal`] 封装的 `nonce || ciphertext_with_tag` 密文。
pub fn aes128_gcm_open(key: &[u8], sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, CipherError> {
    if sealed.len() < AES_GCM_NONCE_BYTES + AEAD_TAG_BYTES {
        return Err(CipherError::CiphertextTooShort);
    }
    let (nonce, ciphertext) = sealed.split_at(AES_GCM_NONCE_BYTES);
    aes128_gcm_decrypt(key, nonce, ciphertext, aad)
}

/// 使用 32 字节密钥与 12 字节唯一 Nonce 执行 ChaCha20-Poly1305（RFC 8439）认证加密。
pub fn chacha20_poly1305_encrypt(
    key: &[u8],
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    check_key_len(key, CHACHA20_KEY_BYTES)?;
    let nonce_arr = expect_nonce::<CHACHA20_NONCE_BYTES>(nonce)?;
    let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| CipherError::EncryptFailed)?;
    cipher
        .encrypt(
            &ChaChaNonce::from(nonce_arr),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CipherError::EncryptFailed)
}

/// 使用 32 字节密钥与 12 字节 Nonce 执行 ChaCha20-Poly1305 认证解密。
pub fn chacha20_poly1305_decrypt(
    key: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    check_key_len(key, CHACHA20_KEY_BYTES)?;
    let nonce_arr = expect_nonce::<CHACHA20_NONCE_BYTES>(nonce)?;
    let cipher = ChaCha20Poly1305::new_from_slice(key).map_err(|_| CipherError::DecryptFailed)?;
    cipher
        .decrypt(
            &ChaChaNonce::from(nonce_arr),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CipherError::DecryptFailed)
}

/// 自动生成 12 字节随机 Nonce 并输出 `nonce || ciphertext_with_tag` 的 ChaCha20-Poly1305 密文。
pub fn chacha20_poly1305_seal(
    key: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let mut nonce = [0u8; CHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;
    let ciphertext = chacha20_poly1305_encrypt(key, &nonce, plaintext, aad)?;
    Ok(concat_nonce_and_ct(&nonce, &ciphertext))
}

/// 解开由 [`chacha20_poly1305_seal`] 封装的密文。
pub fn chacha20_poly1305_open(
    key: &[u8],
    sealed: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if sealed.len() < CHACHA20_NONCE_BYTES + AEAD_TAG_BYTES {
        return Err(CipherError::CiphertextTooShort);
    }
    let (nonce, ciphertext) = sealed.split_at(CHACHA20_NONCE_BYTES);
    chacha20_poly1305_decrypt(key, nonce, ciphertext, aad)
}

/// 使用 32 字节密钥与 24 字节扩展 Nonce 执行 XChaCha20-Poly1305 认证加密。
pub fn xchacha20_poly1305_encrypt(
    key: &[u8],
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    check_key_len(key, CHACHA20_KEY_BYTES)?;
    let nonce_arr = expect_nonce::<XCHACHA20_NONCE_BYTES>(nonce)?;
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| CipherError::EncryptFailed)?;
    cipher
        .encrypt(
            &XNonce::from(nonce_arr),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CipherError::EncryptFailed)
}

/// 使用 32 字节密钥与 24 字节扩展 Nonce 执行 XChaCha20-Poly1305 认证解密。
pub fn xchacha20_poly1305_decrypt(
    key: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    check_key_len(key, CHACHA20_KEY_BYTES)?;
    let nonce_arr = expect_nonce::<XCHACHA20_NONCE_BYTES>(nonce)?;
    let cipher = XChaCha20Poly1305::new_from_slice(key).map_err(|_| CipherError::DecryptFailed)?;
    cipher
        .decrypt(
            &XNonce::from(nonce_arr),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CipherError::DecryptFailed)
}

/// 自动生成 24 字节随机扩展 Nonce 并输出 `nonce || ciphertext_with_tag` 的 XChaCha20-Poly1305 密文。
pub fn xchacha20_poly1305_seal(
    key: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let mut nonce = [0u8; XCHACHA20_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;
    let ciphertext = xchacha20_poly1305_encrypt(key, &nonce, plaintext, aad)?;
    Ok(concat_nonce_and_ct(&nonce, &ciphertext))
}

/// 解开由 [`xchacha20_poly1305_seal`] 封装的密文。
pub fn xchacha20_poly1305_open(
    key: &[u8],
    sealed: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if sealed.len() < XCHACHA20_NONCE_BYTES + AEAD_TAG_BYTES {
        return Err(CipherError::CiphertextTooShort);
    }
    let (nonce, ciphertext) = sealed.split_at(XCHACHA20_NONCE_BYTES);
    xchacha20_poly1305_decrypt(key, nonce, ciphertext, aad)
}

fn check_key_len(key: &[u8], expected: usize) -> Result<(), CipherError> {
    if key.len() != expected {
        return Err(CipherError::InvalidKeyLength {
            expected,
            actual: key.len(),
        });
    }
    Ok(())
}

fn expect_nonce<const N: usize>(nonce: &[u8]) -> Result<[u8; N], CipherError> {
    nonce
        .try_into()
        .map_err(|_| CipherError::InvalidNonceLength {
            expected: N,
            actual: nonce.len(),
        })
}

fn concat_nonce_and_ct(nonce: &[u8], ciphertext: &[u8]) -> Vec<u8> {
    let mut sealed = Vec::with_capacity(nonce.len() + ciphertext.len());
    sealed.extend_from_slice(nonce);
    sealed.extend_from_slice(ciphertext);
    sealed
}
