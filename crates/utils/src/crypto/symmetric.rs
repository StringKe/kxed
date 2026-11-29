//! 对称加解密：AES-256-GCM 认证加密，以及仅用于兼容外部协议的 AES-128/256-CBC（PKCS7）。

use super::{fill_random_bytes, CipherError};
use aes::cipher::block_padding::Pkcs7;
use aes::cipher::{BlockModeDecrypt, BlockModeEncrypt, KeyIvInit};
use aes::{Aes128, Aes256};
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};

/// AES-128 密钥字节长度。
pub const AES128_KEY_BYTES: usize = 16;
/// AES-256 密钥字节长度。
pub const AES256_KEY_BYTES: usize = 32;
/// AES-GCM 标准 Nonce 字节长度（96 位）。
pub const AES_GCM_NONCE_BYTES: usize = 12;
/// AES-CBC 分组初始向量字节长度（128 位）。
pub const AES_CBC_IV_BYTES: usize = 16;

type Aes128CbcEnc = cbc::Encryptor<Aes128>;
type Aes128CbcDec = cbc::Decryptor<Aes128>;
type Aes256CbcEnc = cbc::Encryptor<Aes256>;
type Aes256CbcDec = cbc::Decryptor<Aes256>;

/// 使用调用方显式提供的 12 字节唯一 Nonce 执行 AES-256-GCM 认证加密（支持附加认证数据 AAD）。
pub fn aes256_gcm_encrypt(
    key: &[u8],
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if key.len() != AES256_KEY_BYTES {
        return Err(CipherError::InvalidKeyLength {
            expected: AES256_KEY_BYTES,
            actual: key.len(),
        });
    }
    if nonce.len() != AES_GCM_NONCE_BYTES {
        return Err(CipherError::InvalidNonceLength {
            expected: AES_GCM_NONCE_BYTES,
            actual: nonce.len(),
        });
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CipherError::EncryptFailed)?;
    let nonce_arr: [u8; AES_GCM_NONCE_BYTES] =
        nonce
            .try_into()
            .map_err(|_| CipherError::InvalidNonceLength {
                expected: AES_GCM_NONCE_BYTES,
                actual: nonce.len(),
            })?;
    cipher
        .encrypt(
            &Nonce::from(nonce_arr),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| CipherError::EncryptFailed)
}

/// 使用 12 字节 Nonce 与 AAD 执行 AES-256-GCM 认证解密，标签篡改或密钥错误时返回 `CipherError::DecryptFailed`。
pub fn aes256_gcm_decrypt(
    key: &[u8],
    nonce: &[u8],
    ciphertext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>, CipherError> {
    if key.len() != AES256_KEY_BYTES {
        return Err(CipherError::InvalidKeyLength {
            expected: AES256_KEY_BYTES,
            actual: key.len(),
        });
    }
    if nonce.len() != AES_GCM_NONCE_BYTES {
        return Err(CipherError::InvalidNonceLength {
            expected: AES_GCM_NONCE_BYTES,
            actual: nonce.len(),
        });
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| CipherError::DecryptFailed)?;
    let nonce_arr: [u8; AES_GCM_NONCE_BYTES] =
        nonce
            .try_into()
            .map_err(|_| CipherError::InvalidNonceLength {
                expected: AES_GCM_NONCE_BYTES,
                actual: nonce.len(),
            })?;
    cipher
        .decrypt(
            &Nonce::from(nonce_arr),
            Payload {
                msg: ciphertext,
                aad,
            },
        )
        .map_err(|_| CipherError::DecryptFailed)
}

/// 自动生成 12 字节随机 Nonce 并输出 `nonce || ciphertext_with_tag` 封装密文。
pub fn aes256_gcm_seal(key: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>, CipherError> {
    let mut nonce = [0u8; AES_GCM_NONCE_BYTES];
    fill_random_bytes(&mut nonce)?;
    let ciphertext = aes256_gcm_encrypt(key, &nonce, plaintext, aad)?;
    let mut sealed = Vec::with_capacity(AES_GCM_NONCE_BYTES + ciphertext.len());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&ciphertext);
    Ok(sealed)
}

/// 解开由 [`aes256_gcm_seal`] 封装的 `nonce || ciphertext_with_tag` 密文。
pub fn aes256_gcm_open(key: &[u8], sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, CipherError> {
    if sealed.len() < AES_GCM_NONCE_BYTES + 16 {
        return Err(CipherError::CiphertextTooShort);
    }
    let (nonce, ciphertext) = sealed.split_at(AES_GCM_NONCE_BYTES);
    aes256_gcm_decrypt(key, nonce, ciphertext, aad)
}

/// AES-128-CBC（PKCS7 填充）加密。CBC 不提供完整性认证，仅用于兼容外部遗留协议；新协议请使用 `aes256_gcm_seal`，若在外部协议中使用 CBC 必须配合独立 Encrypt-then-MAC 校验。
pub fn aes128_cbc_encrypt_pkcs7(
    key: &[u8],
    iv: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let key_arr = expect_key::<AES128_KEY_BYTES>(key)?;
    let iv_arr = expect_iv(iv)?;
    let encryptor = Aes128CbcEnc::new(&key_arr.into(), &iv_arr.into());
    Ok(encryptor.encrypt_padded_vec::<Pkcs7>(plaintext))
}

/// AES-128-CBC（PKCS7 填充）解密。严禁把填充失败与上层校验错误区分返回给不可信调用方，防止 Padding Oracle 攻击。
pub fn aes128_cbc_decrypt_pkcs7(
    key: &[u8],
    iv: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let key_arr = expect_key::<AES128_KEY_BYTES>(key)?;
    let iv_arr = expect_iv(iv)?;
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(AES_CBC_IV_BYTES) {
        return Err(CipherError::DecryptFailed);
    }
    let decryptor = Aes128CbcDec::new(&key_arr.into(), &iv_arr.into());
    decryptor
        .decrypt_padded_vec::<Pkcs7>(ciphertext)
        .map_err(|_| CipherError::DecryptFailed)
}

/// AES-256-CBC（PKCS7 填充）加密。CBC 不提供完整性认证，仅用于兼容外部遗留协议；新协议请使用 `aes256_gcm_seal`，外部协议须在外层做 Encrypt-then-MAC。
pub fn aes256_cbc_encrypt_pkcs7(
    key: &[u8],
    iv: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let key_arr = expect_key::<AES256_KEY_BYTES>(key)?;
    let iv_arr = expect_iv(iv)?;
    let encryptor = Aes256CbcEnc::new(&key_arr.into(), &iv_arr.into());
    Ok(encryptor.encrypt_padded_vec::<Pkcs7>(plaintext))
}

/// AES-256-CBC（PKCS7 填充）解密。任何填充或密文异常统一返回 `CipherError::DecryptFailed`，避免暴露 Padding Oracle 信号。
pub fn aes256_cbc_decrypt_pkcs7(
    key: &[u8],
    iv: &[u8],
    ciphertext: &[u8],
) -> Result<Vec<u8>, CipherError> {
    let key_arr = expect_key::<AES256_KEY_BYTES>(key)?;
    let iv_arr = expect_iv(iv)?;
    if ciphertext.is_empty() || !ciphertext.len().is_multiple_of(AES_CBC_IV_BYTES) {
        return Err(CipherError::DecryptFailed);
    }
    let decryptor = Aes256CbcDec::new(&key_arr.into(), &iv_arr.into());
    decryptor
        .decrypt_padded_vec::<Pkcs7>(ciphertext)
        .map_err(|_| CipherError::DecryptFailed)
}

fn expect_key<const N: usize>(key: &[u8]) -> Result<[u8; N], CipherError> {
    key.try_into().map_err(|_| CipherError::InvalidKeyLength {
        expected: N,
        actual: key.len(),
    })
}

fn expect_iv(iv: &[u8]) -> Result<[u8; AES_CBC_IV_BYTES], CipherError> {
    iv.try_into().map_err(|_| CipherError::InvalidIvLength {
        expected: AES_CBC_IV_BYTES,
        actual: iv.len(),
    })
}
