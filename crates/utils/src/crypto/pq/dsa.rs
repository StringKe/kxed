//! NIST FIPS 204 ML-DSA-65 数字签名算法（纯 Rust 零 C 工具链依赖）。

use crate::crypto::CipherError;
use fips204::ml_dsa_65::{self, PrivateKey, PublicKey};
use fips204::traits::{SerDes, Signer, Verifier};
use std::fmt;
use zeroize::Zeroizing;

/// ML-DSA-65 验签公钥序列化字节长度（1952 字节）。
pub const ML_DSA_65_VERIFYING_KEY_BYTES: usize = ml_dsa_65::PK_LEN;
/// ML-DSA-65 签名私钥序列化字节长度（4032 字节）。
pub const ML_DSA_65_SIGNING_KEY_BYTES: usize = ml_dsa_65::SK_LEN;
/// ML-DSA-65 签名序列化字节长度（3309 字节）。
pub const ML_DSA_65_SIGNATURE_BYTES: usize = ml_dsa_65::SIG_LEN;
/// NIST FIPS 204 允许的签名上下文最大字节长度（255 字节）。
pub const ML_DSA_MAX_CONTEXT_BYTES: usize = 255;

/// ML-DSA-65 签名密钥对，持有验签公钥与离开作用域自动清零的签名私钥。
pub struct MlDsa65KeyPair {
    verifying_key: MlDsa65VerifyingKey,
    signing_key: PrivateKey,
}

impl fmt::Debug for MlDsa65KeyPair {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MlDsa65KeyPair")
            .field("verifying_key", &self.verifying_key)
            .field("signing_key", &"[REDACTED]")
            .finish()
    }
}

impl MlDsa65KeyPair {
    /// 使用操作系统安全随机源生成新的 ML-DSA-65 密钥对。
    pub fn generate() -> Result<Self, CipherError> {
        let (public_key, signing_key) = ml_dsa_65::try_keygen()
            .map_err(|reason| CipherError::RandomUnavailable(reason.to_owned()))?;
        Ok(Self {
            verifying_key: MlDsa65VerifyingKey { inner: public_key },
            signing_key,
        })
    }

    /// 从 4032 字节 FIPS 204 私钥编码恢复完整密钥对（自动派生验签公钥）。
    pub fn from_signing_key_bytes(bytes: &[u8]) -> Result<Self, CipherError> {
        if bytes.len() != ML_DSA_65_SIGNING_KEY_BYTES {
            return Err(CipherError::InvalidKeyLength {
                expected: ML_DSA_65_SIGNING_KEY_BYTES,
                actual: bytes.len(),
            });
        }
        let mut array = Zeroizing::new([0u8; ML_DSA_65_SIGNING_KEY_BYTES]);
        array.copy_from_slice(bytes);
        let signing_key = PrivateKey::try_from_bytes(*array)
            .map_err(|reason| CipherError::InvalidKeyEncoding(reason.to_owned()))?;
        let public_key = signing_key.get_public_key();
        Ok(Self {
            verifying_key: MlDsa65VerifyingKey { inner: public_key },
            signing_key,
        })
    }

    /// 返回对应的验签公钥引用。
    pub fn verifying_key(&self) -> &MlDsa65VerifyingKey {
        &self.verifying_key
    }

    /// 导出为 `Zeroizing` 包装的 4032 字节 FIPS 204 私钥编码，离开作用域自动清零。
    pub fn to_signing_key_bytes(&self) -> Zeroizing<[u8; ML_DSA_65_SIGNING_KEY_BYTES]> {
        Zeroizing::new(self.signing_key.clone().into_bytes())
    }

    /// 使用指定域隔离上下文（最多 255 字节）对消息生成 ML-DSA-65 签名。
    pub fn sign(&self, message: &[u8], context: &[u8]) -> Result<MlDsa65Signature, CipherError> {
        if context.len() > ML_DSA_MAX_CONTEXT_BYTES {
            return Err(CipherError::InvalidContextLength {
                max: ML_DSA_MAX_CONTEXT_BYTES,
                actual: context.len(),
            });
        }
        let bytes = self
            .signing_key
            .try_sign(message, context)
            .map_err(|_| CipherError::EncryptFailed)?;
        Ok(MlDsa65Signature { bytes })
    }

    /// 使用本密钥对的公钥校验带上下文的 ML-DSA-65 签名。
    pub fn verify(
        &self,
        message: &[u8],
        context: &[u8],
        signature: &MlDsa65Signature,
    ) -> Result<(), CipherError> {
        self.verifying_key.verify(message, context, signature)
    }
}

/// ML-DSA-65 验签公钥（固定 1952 字节）。
#[derive(Clone)]
pub struct MlDsa65VerifyingKey {
    inner: PublicKey,
}

impl fmt::Debug for MlDsa65VerifyingKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MlDsa65VerifyingKey")
            .field("len", &ML_DSA_65_VERIFYING_KEY_BYTES)
            .finish()
    }
}

impl PartialEq for MlDsa65VerifyingKey {
    fn eq(&self, other: &Self) -> bool {
        self.to_bytes() == other.to_bytes()
    }
}

impl Eq for MlDsa65VerifyingKey {}

impl MlDsa65VerifyingKey {
    /// 从 1952 字节 FIPS 204 编码反序列化验签公钥。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CipherError> {
        let array: [u8; ML_DSA_65_VERIFYING_KEY_BYTES] =
            bytes
                .try_into()
                .map_err(|_| CipherError::InvalidKeyLength {
                    expected: ML_DSA_65_VERIFYING_KEY_BYTES,
                    actual: bytes.len(),
                })?;
        let inner = PublicKey::try_from_bytes(array)
            .map_err(|reason| CipherError::InvalidKeyEncoding(reason.to_owned()))?;
        Ok(Self { inner })
    }

    /// 导出为 1952 字节 FIPS 204 编码。
    pub fn to_bytes(&self) -> [u8; ML_DSA_65_VERIFYING_KEY_BYTES] {
        self.inner.clone().into_bytes()
    }

    /// 校验带上下文（最多 255 字节）的 ML-DSA-65 签名，失败返回 `CipherError::VerifyFailed`。
    pub fn verify(
        &self,
        message: &[u8],
        context: &[u8],
        signature: &MlDsa65Signature,
    ) -> Result<(), CipherError> {
        if context.len() > ML_DSA_MAX_CONTEXT_BYTES {
            return Err(CipherError::InvalidContextLength {
                max: ML_DSA_MAX_CONTEXT_BYTES,
                actual: context.len(),
            });
        }
        if self.inner.verify(message, &signature.bytes, context) {
            Ok(())
        } else {
            Err(CipherError::VerifyFailed)
        }
    }
}

/// ML-DSA-65 数字签名（固定 3309 字节）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MlDsa65Signature {
    bytes: [u8; ML_DSA_65_SIGNATURE_BYTES],
}

impl MlDsa65Signature {
    /// 从 3309 字节 FIPS 204 编码构造签名对象。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CipherError> {
        let array: [u8; ML_DSA_65_SIGNATURE_BYTES] =
            bytes
                .try_into()
                .map_err(|_| CipherError::InvalidKeyLength {
                    expected: ML_DSA_65_SIGNATURE_BYTES,
                    actual: bytes.len(),
                })?;
        Ok(Self { bytes: array })
    }

    /// 导出为 3309 字节签名数组。
    pub fn to_bytes(&self) -> [u8; ML_DSA_65_SIGNATURE_BYTES] {
        self.bytes
    }

    /// 返回 3309 字节签名只读引用。
    pub fn as_bytes(&self) -> &[u8; ML_DSA_65_SIGNATURE_BYTES] {
        &self.bytes
    }
}
