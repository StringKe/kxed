//! NIST FIPS 203 ML-KEM-768 密钥封装机制（纯 Rust 零 C 工具链依赖）。

use crate::crypto::{is_constant_time_eq, CipherError};
use fips203::ml_kem_768::{self, CipherText, DecapsKey, EncapsKey, KG};
use fips203::traits::{Decaps, Encaps, KeyGen, SerDes};
use std::fmt;
use zeroize::Zeroizing;

/// ML-KEM-768 封装公钥序列化字节长度（1184 字节）。
pub const ML_KEM_768_ENCAP_KEY_BYTES: usize = ml_kem_768::EK_LEN;
/// ML-KEM-768 解封私钥序列化字节长度（2400 字节）。
pub const ML_KEM_768_DECAP_KEY_BYTES: usize = ml_kem_768::DK_LEN;
/// ML-KEM-768 密文序列化字节长度（1088 字节）。
pub const ML_KEM_768_CIPHERTEXT_BYTES: usize = ml_kem_768::CT_LEN;
/// ML-KEM-768 共享密钥字节长度（32 字节）。
pub const ML_KEM_768_SHARED_SECRET_BYTES: usize = fips203::SSK_LEN;

/// ML-KEM-768 密钥对，包含封装公钥与自动清零的解封私钥。
pub struct MlKem768KeyPair {
    encapsulation_key: MlKem768EncapsulationKey,
    decapsulation_key: MlKem768DecapsulationKey,
}

impl fmt::Debug for MlKem768KeyPair {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MlKem768KeyPair")
            .field("encapsulation_key", &self.encapsulation_key)
            .field("decapsulation_key", &"[REDACTED]")
            .finish()
    }
}

impl MlKem768KeyPair {
    /// 使用操作系统安全随机源生成新的 ML-KEM-768 密钥对。
    pub fn generate() -> Result<Self, CipherError> {
        let (ek, dk) =
            KG::try_keygen().map_err(|reason| CipherError::RandomUnavailable(reason.to_owned()))?;
        Ok(Self {
            encapsulation_key: MlKem768EncapsulationKey { inner: ek },
            decapsulation_key: MlKem768DecapsulationKey { inner: dk },
        })
    }

    /// 返回封装公钥引用。
    pub fn encapsulation_key(&self) -> &MlKem768EncapsulationKey {
        &self.encapsulation_key
    }

    /// 返回解封私钥引用。
    pub fn decapsulation_key(&self) -> &MlKem768DecapsulationKey {
        &self.decapsulation_key
    }

    /// 拆分为独立的封装公钥与解封私钥。
    pub fn into_parts(self) -> (MlKem768EncapsulationKey, MlKem768DecapsulationKey) {
        (self.encapsulation_key, self.decapsulation_key)
    }
}

/// ML-KEM-768 封装公钥（用于生成共享密钥与 KEM 密文）。
#[derive(Clone)]
pub struct MlKem768EncapsulationKey {
    inner: EncapsKey,
}

impl fmt::Debug for MlKem768EncapsulationKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MlKem768EncapsulationKey")
            .field("len", &ML_KEM_768_ENCAP_KEY_BYTES)
            .finish()
    }
}

impl PartialEq for MlKem768EncapsulationKey {
    fn eq(&self, other: &Self) -> bool {
        self.to_bytes() == other.to_bytes()
    }
}

impl Eq for MlKem768EncapsulationKey {}

impl MlKem768EncapsulationKey {
    /// 从 1184 字节 FIPS 203 编码反序列化封装公钥。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CipherError> {
        let array: [u8; ML_KEM_768_ENCAP_KEY_BYTES] =
            bytes
                .try_into()
                .map_err(|_| CipherError::InvalidKeyLength {
                    expected: ML_KEM_768_ENCAP_KEY_BYTES,
                    actual: bytes.len(),
                })?;
        let inner = EncapsKey::try_from_bytes(array)
            .map_err(|reason| CipherError::InvalidKeyEncoding(reason.to_owned()))?;
        Ok(Self { inner })
    }

    /// 导出为 1184 字节 FIPS 203 编码。
    pub fn to_bytes(&self) -> [u8; ML_KEM_768_ENCAP_KEY_BYTES] {
        self.inner.clone().into_bytes()
    }

    /// 封装生成新的 32 字节共享密钥与 1088 字节 KEM 密文。
    pub fn encapsulate(&self) -> Result<(MlKem768Ciphertext, MlKem768SharedSecret), CipherError> {
        let (shared, ciphertext) = self
            .inner
            .try_encaps()
            .map_err(|reason| CipherError::RandomUnavailable(reason.to_owned()))?;
        Ok((
            MlKem768Ciphertext { inner: ciphertext },
            MlKem768SharedSecret {
                bytes: Zeroizing::new(shared.into_bytes()),
            },
        ))
    }
}

/// ML-KEM-768 解封私钥（离开作用域时底层私钥材料自动清零）。
#[derive(Clone)]
pub struct MlKem768DecapsulationKey {
    inner: DecapsKey,
}

impl fmt::Debug for MlKem768DecapsulationKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MlKem768DecapsulationKey([REDACTED])")
    }
}

impl MlKem768DecapsulationKey {
    /// 从 2400 字节 FIPS 203 编码反序列化解封私钥。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CipherError> {
        let mut array = Zeroizing::new([0u8; ML_KEM_768_DECAP_KEY_BYTES]);
        if bytes.len() != ML_KEM_768_DECAP_KEY_BYTES {
            return Err(CipherError::InvalidKeyLength {
                expected: ML_KEM_768_DECAP_KEY_BYTES,
                actual: bytes.len(),
            });
        }
        array.copy_from_slice(bytes);
        let inner = DecapsKey::try_from_bytes(*array)
            .map_err(|reason| CipherError::InvalidKeyEncoding(reason.to_owned()))?;
        Ok(Self { inner })
    }

    /// 导出为 `Zeroizing` 包装的 2400 字节 FIPS 203 编码，离开作用域自动清零。
    pub fn to_bytes(&self) -> Zeroizing<[u8; ML_KEM_768_DECAP_KEY_BYTES]> {
        Zeroizing::new(self.inner.clone().into_bytes())
    }

    /// 解封 KEM 密文并恢复 32 字节共享密钥（隐式拒绝语义遵循 FIPS 203）。
    pub fn decapsulate(
        &self,
        ciphertext: &MlKem768Ciphertext,
    ) -> Result<MlKem768SharedSecret, CipherError> {
        let shared = self
            .inner
            .try_decaps(&ciphertext.inner)
            .map_err(|_| CipherError::DecryptFailed)?;
        Ok(MlKem768SharedSecret {
            bytes: Zeroizing::new(shared.into_bytes()),
        })
    }
}

/// ML-KEM-768 封装密文（固定 1088 字节）。
#[derive(Clone)]
pub struct MlKem768Ciphertext {
    inner: CipherText,
}

impl fmt::Debug for MlKem768Ciphertext {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MlKem768Ciphertext")
            .field("len", &ML_KEM_768_CIPHERTEXT_BYTES)
            .finish()
    }
}

impl PartialEq for MlKem768Ciphertext {
    fn eq(&self, other: &Self) -> bool {
        self.to_bytes() == other.to_bytes()
    }
}

impl Eq for MlKem768Ciphertext {}

impl MlKem768Ciphertext {
    /// 从 1088 字节 FIPS 203 编码反序列化密文。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, CipherError> {
        if bytes.len() < ML_KEM_768_CIPHERTEXT_BYTES {
            return Err(CipherError::CiphertextTooShort);
        }
        let array: [u8; ML_KEM_768_CIPHERTEXT_BYTES] = bytes
            .try_into()
            .map_err(|_| CipherError::InvalidKeyEncoding("unexpected ciphertext length".into()))?;
        let inner = CipherText::try_from_bytes(array)
            .map_err(|reason| CipherError::InvalidKeyEncoding(reason.to_owned()))?;
        Ok(Self { inner })
    }

    /// 导出为 1088 字节 FIPS 203 编码。
    pub fn to_bytes(&self) -> [u8; ML_KEM_768_CIPHERTEXT_BYTES] {
        self.inner.clone().into_bytes()
    }
}

/// ML-KEM-768 32 字节共享密钥，离开作用域自动清零，等值比较采用常量时间。
#[derive(Clone)]
pub struct MlKem768SharedSecret {
    bytes: Zeroizing<[u8; ML_KEM_768_SHARED_SECRET_BYTES]>,
}

impl MlKem768SharedSecret {
    /// 返回 32 字节共享密钥只读引用。
    pub fn as_bytes(&self) -> &[u8; ML_KEM_768_SHARED_SECRET_BYTES] {
        &self.bytes
    }
}

impl PartialEq for MlKem768SharedSecret {
    fn eq(&self, other: &Self) -> bool {
        is_constant_time_eq(self.bytes.as_slice(), other.bytes.as_slice())
    }
}

impl Eq for MlKem768SharedSecret {}

impl fmt::Debug for MlKem768SharedSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("MlKem768SharedSecret([REDACTED])")
    }
}
