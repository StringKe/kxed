//! 纯 Rust RSA 加解密与验签（`crypto-rsa` feature）：支持 PEM / DER 解析、OAEP-SHA256 与 PKCS1v15。

use super::CipherError;
use rsa::pkcs1::{
    DecodeRsaPrivateKey, DecodeRsaPublicKey, EncodeRsaPrivateKey, EncodeRsaPublicKey,
};
use rsa::pkcs8::{
    DecodePrivateKey, DecodePublicKey, EncodePrivateKey, EncodePublicKey, LineEnding,
};
use rsa::sha2::Sha256;
use rsa::traits::PublicKeyParts;
use zeroize::Zeroizing;

/// 封装后的纯 Rust RSA 公钥，支持 SPKI (PKCS#8) 与 PKCS#1 PEM/DER 解析。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPublicKey {
    inner: rsa::PublicKey,
}

/// 封装后的纯 Rust RSA 私钥，支持 PKCS#8 与 PKCS#1 PEM/DER 解析与 OAEP / PKCS1v15 操作。
#[derive(Clone, Debug)]
pub struct RsaPrivateKey {
    inner: rsa::PrivateKey,
}

impl RsaPublicKey {
    /// 从 PEM 文本解析 RSA 公钥（自动兼容 `BEGIN PUBLIC KEY` 与 `BEGIN RSA PUBLIC KEY`）。
    pub fn from_pem(pem: &str) -> Result<Self, CipherError> {
        let trimmed = pem.trim();
        let inner = rsa::PublicKey::from_public_key_pem(trimmed)
            .or_else(|_| rsa::PublicKey::from_pkcs1_pem(trimmed))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        Ok(Self { inner })
    }

    /// 从 DER 字节解析 RSA 公钥（自动兼容 SPKI 与 PKCS#1 DER）。
    pub fn from_der(der: &[u8]) -> Result<Self, CipherError> {
        let inner = rsa::PublicKey::from_public_key_der(der)
            .or_else(|_| rsa::PublicKey::from_pkcs1_der(der))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        Ok(Self { inner })
    }

    /// 导出为标准 SPKI (`BEGIN PUBLIC KEY`) PEM 字符串。
    pub fn to_pkcs8_pem(&self) -> Result<String, CipherError> {
        self.inner
            .to_public_key_pem(LineEnding::LF)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))
    }

    /// 导出为 PKCS#1 (`BEGIN RSA PUBLIC KEY`) PEM 字符串。
    pub fn to_pkcs1_pem(&self) -> Result<String, CipherError> {
        self.inner
            .to_pkcs1_pem(LineEnding::LF)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))
    }

    /// 导出为标准 SPKI DER 字节。
    pub fn to_pkcs8_der(&self) -> Result<Vec<u8>, CipherError> {
        self.inner
            .to_public_key_der()
            .map(|doc| doc.as_bytes().to_vec())
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))
    }

    /// 公钥模数位长（如 2048、3072、4096）。
    pub fn key_bits(&self) -> usize {
        self.inner.size() * 8
    }

    /// 使用 RSA-OAEP (SHA-256) 加密明文（新协议默认推荐）。
    pub fn encrypt_oaep_sha256(&self, plaintext: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .oaep_encrypt::<Sha256>(plaintext)
            .map_err(|_| CipherError::EncryptFailed)
    }

    /// 使用 RSA-PKCS1v15 加密明文（仅用于兼容既有外部加密协议信封，新协议请使用 OAEP）。
    pub fn encrypt_pkcs1v15(&self, plaintext: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .pkcs1v15_encrypt(plaintext)
            .map_err(|_| CipherError::EncryptFailed)
    }

    /// 校验 RSA-PKCS1v15 (SHA-256) 签名，不通过时返回 `CipherError::VerifyFailed`。
    pub fn verify_pkcs1v15_sha256(
        &self,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), CipherError> {
        self.inner
            .pkcs1v15_verify::<Sha256>(message, signature)
            .map_err(|_| CipherError::VerifyFailed)
    }

    /// 校验 RSA-PSS (SHA-256) 签名，不通过时返回 `CipherError::VerifyFailed`。
    pub fn verify_pss_sha256(&self, message: &[u8], signature: &[u8]) -> Result<(), CipherError> {
        self.inner
            .pss_verify::<Sha256>(message, signature)
            .map_err(|_| CipherError::VerifyFailed)
    }
}

impl RsaPrivateKey {
    /// 从 PEM 文本解析 RSA 私钥（自动兼容 `BEGIN PRIVATE KEY` PKCS#8 与 `BEGIN RSA PRIVATE KEY` PKCS#1）。
    pub fn from_pem(pem: &str) -> Result<Self, CipherError> {
        let trimmed = pem.trim();
        let inner = rsa::PrivateKey::from_pkcs8_pem(trimmed)
            .or_else(|_| rsa::PrivateKey::from_pkcs1_pem(trimmed))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        Ok(Self { inner })
    }

    /// 从 DER 字节解析 RSA 私钥（自动兼容 PKCS#8 与 PKCS#1 DER）。
    pub fn from_der(der: &[u8]) -> Result<Self, CipherError> {
        let inner = rsa::PrivateKey::from_pkcs8_der(der)
            .or_else(|_| rsa::PrivateKey::from_pkcs1_der(der))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        Ok(Self { inner })
    }

    /// 使用操作系统安全随机源生成指定位数的 RSA 密钥对（至少 2048 位以保障安全基线）。
    pub fn generate(bits: usize) -> Result<Self, CipherError> {
        if bits < 2048 {
            return Err(CipherError::InvalidKeyLength {
                expected: 2048,
                actual: bits,
            });
        }
        let inner = rsa::PrivateKey::new(&mut OsCsprng, bits)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        Ok(Self { inner })
    }

    /// 派生对应的 RSA 公钥。
    pub fn to_public_key(&self) -> RsaPublicKey {
        RsaPublicKey {
            inner: self.inner.to_public_key(),
        }
    }

    /// 导出为 PKCS#8 (`BEGIN PRIVATE KEY`) PEM 字符串，离开作用域后自动清零内存。
    pub fn to_pkcs8_pem(&self) -> Result<Zeroizing<String>, CipherError> {
        self.inner
            .to_pkcs8_pem(LineEnding::LF)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))
    }

    /// 导出为 PKCS#1 (`BEGIN RSA PRIVATE KEY`) PEM 字符串，离开作用域后自动清零内存。
    pub fn to_pkcs1_pem(&self) -> Result<Zeroizing<String>, CipherError> {
        self.inner
            .to_pkcs1_pem(LineEnding::LF)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))
    }

    /// 导出为 PKCS#8 DER 字节，离开作用域后自动清零内存。
    pub fn to_pkcs8_der(&self) -> Result<Zeroizing<Vec<u8>>, CipherError> {
        self.inner
            .to_pkcs8_der()
            .map(|doc| Zeroizing::new(doc.as_bytes().to_vec()))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))
    }

    /// 使用 RSA-OAEP (SHA-256) 解密密文。
    pub fn decrypt_oaep_sha256(&self, ciphertext: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .oaep_decrypt::<Sha256>(ciphertext)
            .map_err(|_| CipherError::DecryptFailed)
    }

    /// 使用 RSA-PKCS1v15 解密密文（兼容既有外部加密协议信封；失败时统一返回 `DecryptFailed`）。
    pub fn decrypt_pkcs1v15(&self, ciphertext: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .pkcs1v15_decrypt(ciphertext)
            .map_err(|_| CipherError::DecryptFailed)
    }

    /// 生成 RSA-PKCS1v15 (SHA-256) 签名。
    pub fn sign_pkcs1v15_sha256(&self, message: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .pkcs1v15_sign::<Sha256>(message)
            .map_err(|_| CipherError::EncryptFailed)
    }

    /// 生成 RSA-PSS (SHA-256) 签名。
    pub fn sign_pss_sha256(&self, message: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .pss_sign::<Sha256>(message)
            .map_err(|_| CipherError::EncryptFailed)
    }
}

struct OsCsprng;

impl rsa::rand_core::TryRng for OsCsprng {
    type Error = getrandom::Error;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut buf = [0u8; 4];
        getrandom::fill(&mut buf)?;
        Ok(u32::from_le_bytes(buf))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut buf = [0u8; 8];
        getrandom::fill(&mut buf)?;
        Ok(u64::from_le_bytes(buf))
    }

    fn try_fill_bytes(&mut self, dst: &mut [u8]) -> Result<(), Self::Error> {
        getrandom::fill(dst)
    }
}

impl rsa::rand_core::TryCryptoRng for OsCsprng {}
