//! 纯 Rust RSA 加解密与验签（`crypto-rsa` feature，仅作传统系统互操作兼容）。
//! 加密优先使用 OAEP-SHA256 而非 PKCS#1 v1.5；长期机密数据应改用对称或后量子混合加密（`crypto-pq`）。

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

/// RSA 密钥允许的最小模数位长（拒绝弱于 2048 位的密钥）。
pub const RSA_MIN_KEY_BITS: usize = 2048;

/// 封装后的纯 Rust RSA 公钥（仅用于传统系统互操作），支持 SPKI 与 PKCS#1 PEM/DER 解析。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RsaPublicKey {
    inner: rsa::PublicKey,
}

/// 封装后的纯 Rust RSA 私钥（仅用于传统系统互操作），长期机密数据请改用对称或后量子混合加密。
#[derive(Clone, Debug)]
pub struct RsaPrivateKey {
    inner: rsa::PrivateKey,
}

impl RsaPublicKey {
    /// 从 PEM 文本解析 RSA 公钥（兼容 SPKI 与 PKCS#1），拒绝小于 2048 位的弱密钥。
    pub fn from_pem(pem: &str) -> Result<Self, CipherError> {
        let trimmed = pem.trim();
        let inner = rsa::PublicKey::from_public_key_pem(trimmed)
            .or_else(|_| rsa::PublicKey::from_pkcs1_pem(trimmed))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        ensure_min_rsa_bits(modulus_bits(&inner))?;
        Ok(Self { inner })
    }

    /// 从 DER 字节解析 RSA 公钥（兼容 SPKI 与 PKCS#1），拒绝小于 2048 位的弱密钥。
    pub fn from_der(der: &[u8]) -> Result<Self, CipherError> {
        let inner = rsa::PublicKey::from_public_key_der(der)
            .or_else(|_| rsa::PublicKey::from_pkcs1_der(der))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        ensure_min_rsa_bits(modulus_bits(&inner))?;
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
        modulus_bits(&self.inner)
    }

    /// 使用 RSA-OAEP (SHA-256) 加密明文（传统 RSA 互操作默认推荐，优先于 PKCS#1 v1.5）。
    pub fn encrypt_oaep_sha256(&self, plaintext: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .oaep_encrypt::<Sha256>(plaintext)
            .map_err(|_| CipherError::EncryptFailed)
    }

    /// 使用 RSA-PKCS1v15 加密明文（仅兼容既有外部信封，新互操作优先使用 OAEP-SHA256）。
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
    /// 从 PEM 文本解析 RSA 私钥（兼容 PKCS#8 与 PKCS#1），拒绝小于 2048 位的弱密钥。
    pub fn from_pem(pem: &str) -> Result<Self, CipherError> {
        let trimmed = pem.trim();
        let inner = rsa::PrivateKey::from_pkcs8_pem(trimmed)
            .or_else(|_| rsa::PrivateKey::from_pkcs1_pem(trimmed))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        ensure_min_rsa_bits(modulus_bits(&inner))?;
        Ok(Self { inner })
    }

    /// 从 DER 字节解析 RSA 私钥（兼容 PKCS#8 与 PKCS#1），拒绝小于 2048 位的弱密钥。
    pub fn from_der(der: &[u8]) -> Result<Self, CipherError> {
        let inner = rsa::PrivateKey::from_pkcs8_der(der)
            .or_else(|_| rsa::PrivateKey::from_pkcs1_der(der))
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        ensure_min_rsa_bits(modulus_bits(&inner))?;
        Ok(Self { inner })
    }

    /// 生成指定位数的 RSA 密钥对（至少 2048 位，仅作传统互操作，长期机密请用对称或后量子方案）。
    pub fn generate(bits: usize) -> Result<Self, CipherError> {
        ensure_min_rsa_bits(bits)?;
        let inner = rsa::PrivateKey::new(&mut OsCsprng, bits)
            .map_err(|error| CipherError::InvalidKeyEncoding(error.to_string()))?;
        ensure_min_rsa_bits(modulus_bits(&inner))?;
        Ok(Self { inner })
    }

    /// 私钥模数位长（如 2048、3072、4096）。
    pub fn key_bits(&self) -> usize {
        modulus_bits(&self.inner)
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

    /// 使用 RSA-OAEP (SHA-256) 解密密文（传统 RSA 互操作默认推荐）。
    pub fn decrypt_oaep_sha256(&self, ciphertext: &[u8]) -> Result<Vec<u8>, CipherError> {
        self.inner
            .oaep_decrypt::<Sha256>(ciphertext)
            .map_err(|_| CipherError::DecryptFailed)
    }

    /// 使用 RSA-PKCS1v15 解密密文（仅兼容既有外部信封，失败统一返回 `DecryptFailed`）。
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

fn modulus_bits(key: &impl PublicKeyParts) -> usize {
    key.n().bit_width() as usize
}

fn ensure_min_rsa_bits(actual_bits: usize) -> Result<(), CipherError> {
    if actual_bits < RSA_MIN_KEY_BITS {
        return Err(CipherError::KeyTooWeak {
            min_bits: RSA_MIN_KEY_BITS,
            actual_bits,
        });
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_rsa_keys_shorter_than_2048_bits() {
        assert_eq!(
            RsaPrivateKey::generate(1024).unwrap_err(),
            CipherError::KeyTooWeak {
                min_bits: RSA_MIN_KEY_BITS,
                actual_bits: 1024,
            }
        );

        let weak_priv = rsa::PrivateKey::new(&mut OsCsprng, 1024).unwrap();
        let weak_pub = weak_priv.to_public_key();
        let priv_pem = weak_priv.to_pkcs8_pem(LineEnding::LF).unwrap();
        let priv_der = weak_priv.to_pkcs8_der().unwrap();
        let pub_pem = weak_pub.to_public_key_pem(LineEnding::LF).unwrap();
        let pub_der = weak_pub.to_public_key_der().unwrap();

        let expected = CipherError::KeyTooWeak {
            min_bits: RSA_MIN_KEY_BITS,
            actual_bits: 1024,
        };
        assert_eq!(RsaPrivateKey::from_pem(&priv_pem).unwrap_err(), expected);
        assert_eq!(
            RsaPrivateKey::from_der(priv_der.as_bytes()).unwrap_err(),
            expected
        );
        assert_eq!(RsaPublicKey::from_pem(&pub_pem).unwrap_err(), expected);
        assert_eq!(
            RsaPublicKey::from_der(pub_der.as_bytes()).unwrap_err(),
            expected
        );
    }
}
