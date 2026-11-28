//! jsonwebtoken 的 ring 后端。框架的 TLS 已经编译 ring，JWT 再用 aws-lc-rs 会让同一个二进制带两套密码学库。

mod asymmetric;
mod symmetric;

use ::jsonwebtoken::crypto::{CryptoProvider, JwtSigner, JwtVerifier, KeyUtils};
use ::jsonwebtoken::errors::{ErrorKind, Result};
use ::jsonwebtoken::jwk::ThumbprintHash;
use ::jsonwebtoken::{Algorithm, AlgorithmFamily, DecodingKey, EncodingKey};
use asymmetric::{EcSigner, EcVerifier, EdSigner, EdVerifier, RsaSigner, RsaVerifier};
use symmetric::{HmacSigner, HmacVerifier};

/// 只支持签名与验签；kxed 不解析 JWK，`key_utils` 里除摘要外的 JWK 辅助函数调用即 panic。
pub static RING_PROVIDER: CryptoProvider = CryptoProvider {
    signer_factory: signer,
    verifier_factory: verifier,
    key_utils: KeyUtils {
        compute_digest: digest,
        ..KeyUtils::new_unimplemented()
    },
};

/// 进程内第一次调用时安装 ring 后端；应用已经安装了别的后端时保留它。
pub fn install_crypto_provider() {
    let _ = RING_PROVIDER.install_default();
}

fn family(expected: AlgorithmFamily, actual: AlgorithmFamily) -> Result<()> {
    if expected == actual {
        Ok(())
    } else {
        Err(ErrorKind::InvalidKeyFormat.into())
    }
}

fn signer(algorithm: &Algorithm, key: &EncodingKey) -> Result<Box<dyn JwtSigner>> {
    let algorithm = *algorithm;
    Ok(match algorithm {
        Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512 => {
            family(AlgorithmFamily::Hmac, key.family())?;
            Box::new(HmacSigner::new(algorithm, key.as_bytes()))
        }
        Algorithm::ES256 | Algorithm::ES384 => {
            family(AlgorithmFamily::Ec, key.family())?;
            Box::new(EcSigner::new(algorithm, key.as_bytes())?)
        }
        Algorithm::EdDSA => {
            family(AlgorithmFamily::Ed, key.family())?;
            Box::new(EdSigner::new(key.as_bytes())?)
        }
        _ => {
            family(AlgorithmFamily::Rsa, key.family())?;
            Box::new(RsaSigner::new(algorithm, key.as_bytes())?)
        }
    })
}

fn verifier(algorithm: &Algorithm, key: &DecodingKey) -> Result<Box<dyn JwtVerifier>> {
    let algorithm = *algorithm;
    Ok(match algorithm {
        Algorithm::HS256 | Algorithm::HS384 | Algorithm::HS512 => {
            family(AlgorithmFamily::Hmac, key.family())?;
            Box::new(HmacVerifier::new(algorithm, key.try_get_as_bytes()?))
        }
        Algorithm::ES256 | Algorithm::ES384 => {
            family(AlgorithmFamily::Ec, key.family())?;
            Box::new(EcVerifier::new(algorithm, key.clone()))
        }
        Algorithm::EdDSA => {
            family(AlgorithmFamily::Ed, key.family())?;
            Box::new(EdVerifier::new(key.clone()))
        }
        _ => {
            family(AlgorithmFamily::Rsa, key.family())?;
            Box::new(RsaVerifier::new(algorithm, key.clone()))
        }
    })
}

fn digest(data: &[u8], hash: ThumbprintHash) -> Result<Vec<u8>> {
    let algorithm = match hash {
        ThumbprintHash::SHA256 => &ring::digest::SHA256,
        ThumbprintHash::SHA384 => &ring::digest::SHA384,
        ThumbprintHash::SHA512 => &ring::digest::SHA512,
        _ => return Err(ErrorKind::InvalidAlgorithm.into()),
    };
    Ok(ring::digest::digest(algorithm, data).as_ref().to_vec())
}

/// 透传上游 `jsonwebtoken` 公开项，`encode` 与 `decode` 在首次调用时自动安装 `ring` 密码学后端。
pub mod jsonwebtoken {
    pub use ::jsonwebtoken::*;

    use ::jsonwebtoken::errors::Result;
    use serde::de::DeserializeOwned;
    use serde::Serialize;

    /// 确保进程已安装密码学后端并签发编码 JWT。
    pub fn encode<T: Serialize>(header: &Header, claims: &T, key: &EncodingKey) -> Result<String> {
        super::install_crypto_provider();
        ::jsonwebtoken::encode(header, claims, key)
    }

    /// 确保进程已安装密码学后端并验签解码 JWT。
    pub fn decode<T: DeserializeOwned>(
        token: impl AsRef<[u8]>,
        key: &DecodingKey,
        validation: &Validation,
    ) -> Result<TokenData<T>> {
        super::install_crypto_provider();
        ::jsonwebtoken::decode(token, key, validation)
    }
}
