mod jwk;
mod verify;

pub use jwk::{JwkDocument, JwkKey};
pub use verify::{VerifyingKey, VerifyingKeySet};

use super::{OAuthProviderError, SigningKeyConfig};
use crate::auth::jwt::crypto::{install_crypto_provider, jsonwebtoken as jwt};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header};
use jwk::{
    decode_pem_der, ec_p256_thumbprint, parse_rsa_public_key_der, resolve_kid, rsa_thumbprint,
};
use ring::rand::SystemRandom;
use ring::signature::{EcdsaKeyPair, KeyPair, RsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;

const MIN_RSA_MODULUS_BYTES: usize = 256;
const P256_UNCOMPRESSED_BYTES: usize = 65;

/// OAuth 2.1 / OIDC 服务端允许的非对称签名算法白名单（严格拒绝 `none` 与对称 `HS*`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SigningAlgorithm {
    #[default]
    #[serde(rename = "RS256")]
    Rs256,
    #[serde(rename = "ES256")]
    Es256,
}

impl SigningAlgorithm {
    /// 返回 JWA 算法名字符串。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Rs256 => "RS256",
            Self::Es256 => "ES256",
        }
    }

    /// 转换为 `jsonwebtoken::Algorithm`。
    pub const fn into_jsonwebtoken(self) -> Algorithm {
        match self {
            Self::Rs256 => Algorithm::RS256,
            Self::Es256 => Algorithm::ES256,
        }
    }

    /// 校验是否属于允许的签名算法白名单。
    pub const fn from_jsonwebtoken(alg: Algorithm) -> Option<Self> {
        match alg {
            Algorithm::RS256 => Some(Self::Rs256),
            Algorithm::ES256 => Some(Self::Es256),
            _ => None,
        }
    }
}

/// 已加载的非对称签名密钥对（支持 RS256 与 ES256）；私钥仅驻留内存且 `Debug` 脱敏。
#[derive(Clone)]
pub struct SigningKey {
    kid: String,
    algorithm: SigningAlgorithm,
    encoding: EncodingKey,
    decoding: DecodingKey,
    jwk: JwkKey,
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigningKey")
            .field("kid", &self.kid)
            .field("algorithm", &self.algorithm)
            .finish_non_exhaustive()
    }
}

impl SigningKey {
    /// 从 PEM 私钥加载 RS256 密钥（强制 ≥ 2048 bit），`kid` 省略时按 RFC 7638 自动计算。
    pub fn from_rsa_pem(kid: Option<String>, pem: &str) -> Result<Self, OAuthProviderError> {
        install_crypto_provider();
        let der = decode_pem_der(pem)?;
        let pair = RsaKeyPair::from_pkcs8(&der)
            .or_else(|_| RsaKeyPair::from_der(&der))
            .map_err(|_| {
                OAuthProviderError::signing_key(
                    "RSA private key must be valid PKCS#8 or PKCS#1 PEM",
                )
            })?;
        if pair.public().modulus_len() < MIN_RSA_MODULUS_BYTES {
            return Err(OAuthProviderError::signing_key(
                "RSA signing key must be at least 2048 bits",
            ));
        }
        let (n_bytes, e_bytes) = parse_rsa_public_key_der(pair.public_key().as_ref())?;
        let n = URL_SAFE_NO_PAD.encode(n_bytes);
        let e = URL_SAFE_NO_PAD.encode(e_bytes);
        let kid = resolve_kid(kid, &rsa_thumbprint(&n, &e))?;
        let encoding = EncodingKey::from_rsa_pem(pem.as_bytes()).map_err(|_| {
            OAuthProviderError::signing_key("failed to construct RSA signing key from PEM")
        })?;
        let decoding = DecodingKey::from_rsa_raw_components(n_bytes, e_bytes);
        let jwk = JwkKey {
            kty: "RSA".to_owned(),
            public_key_use: "sig".to_owned(),
            alg: SigningAlgorithm::Rs256.as_str().to_owned(),
            kid: kid.clone(),
            n: Some(n),
            e: Some(e),
            crv: None,
            x: None,
            y: None,
        };
        Ok(Self {
            kid,
            algorithm: SigningAlgorithm::Rs256,
            encoding,
            decoding,
            jwk,
        })
    }

    /// 从 PKCS#8 PEM 私钥加载 ES256（NIST P-256）密钥，`kid` 省略时按 RFC 7638 自动计算。
    pub fn from_ec_p256_pem(kid: Option<String>, pem: &str) -> Result<Self, OAuthProviderError> {
        install_crypto_provider();
        let der = decode_pem_der(pem)?;
        let pair =
            EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &der, &SystemRandom::new())
                .map_err(|_| {
                    OAuthProviderError::signing_key(
                        "ES256 private key must be valid P-256 PKCS#8 PEM",
                    )
                })?;
        let pub_bytes = pair.public_key().as_ref();
        if pub_bytes.len() != P256_UNCOMPRESSED_BYTES || pub_bytes[0] != 0x04 {
            return Err(OAuthProviderError::signing_key(
                "unexpected P-256 public key point encoding",
            ));
        }
        let x = URL_SAFE_NO_PAD.encode(&pub_bytes[1..33]);
        let y = URL_SAFE_NO_PAD.encode(&pub_bytes[33..65]);
        let kid = resolve_kid(kid, &ec_p256_thumbprint(&x, &y))?;
        let encoding = EncodingKey::from_ec_pem(pem.as_bytes()).map_err(|_| {
            OAuthProviderError::signing_key("failed to construct EC P-256 signing key from PEM")
        })?;
        let decoding = DecodingKey::from_ec_der(pub_bytes);
        let jwk = JwkKey {
            kty: "EC".to_owned(),
            public_key_use: "sig".to_owned(),
            alg: SigningAlgorithm::Es256.as_str().to_owned(),
            kid: kid.clone(),
            n: None,
            e: None,
            crv: Some("P-256".to_owned()),
            x: Some(x),
            y: Some(y),
        };
        Ok(Self {
            kid,
            algorithm: SigningAlgorithm::Es256,
            encoding,
            decoding,
            jwk,
        })
    }

    /// 按声明算法加载私钥 PEM（兼容环境变量中以字面 `\n` 转义换行的单行 PEM）。
    pub fn from_pem(
        algorithm: SigningAlgorithm,
        kid: Option<String>,
        pem: &str,
    ) -> Result<Self, OAuthProviderError> {
        let normalized = if !pem.contains('\n') && pem.contains("\\n") {
            std::borrow::Cow::Owned(pem.replace("\\n", "\n"))
        } else {
            std::borrow::Cow::Borrowed(pem)
        };
        match algorithm {
            SigningAlgorithm::Rs256 => Self::from_rsa_pem(kid, &normalized),
            SigningAlgorithm::Es256 => Self::from_ec_p256_pem(kid, &normalized),
        }
    }

    /// 从 [`SigningKeyConfig`] 加载签名私钥（支持 `private_key_pem` 与 `private_key_pem_b64`）。
    pub fn from_config(config: &SigningKeyConfig) -> Result<Self, OAuthProviderError> {
        let pem = config.resolve_private_key_pem()?;
        Self::from_pem(config.algorithm, config.kid.clone(), &pem)
    }

    /// 返回密钥标识符 `kid`。
    pub fn kid(&self) -> &str {
        &self.kid
    }

    /// 返回签名算法。
    pub fn algorithm(&self) -> SigningAlgorithm {
        self.algorithm
    }

    /// 返回公开 JWK 表示。
    pub fn jwk(&self) -> &JwkKey {
        &self.jwk
    }

    /// 返回对应的公开验签句柄。
    pub fn verifying_key(&self) -> VerifyingKey {
        VerifyingKey {
            kid: self.kid.clone(),
            algorithm: self.algorithm,
            decoding: self.decoding.clone(),
            jwk: self.jwk.clone(),
        }
    }
}

/// 支持 `current` + 多个 `previous` 密钥并存轮换的签名密钥集。
#[derive(Clone, Debug)]
pub struct SigningKeySet {
    current: SigningKey,
    previous: Vec<SigningKey>,
}

impl SigningKeySet {
    /// 构造签名密钥集；`current` 用于所有新令牌签名，`previous` 保留用于 JWKS 暴露与旧令牌验签。
    pub fn new(current: SigningKey, previous: Vec<SigningKey>) -> Result<Self, OAuthProviderError> {
        let mut kids = HashSet::new();
        kids.insert(current.kid().to_owned());
        for key in &previous {
            if !kids.insert(key.kid().to_owned()) {
                return Err(OAuthProviderError::signing_key(format!(
                    "duplicate signing key kid: {}",
                    key.kid()
                )));
            }
        }
        Ok(Self { current, previous })
    }

    /// 返回当前主签名密钥。
    pub fn current(&self) -> &SigningKey {
        &self.current
    }

    /// 导出包含 `current` 与全部 `previous` 的公开 JWKS 文档。
    pub fn jwks(&self) -> JwkDocument {
        let mut keys = Vec::with_capacity(1 + self.previous.len());
        keys.push(self.current.jwk.clone());
        keys.extend(self.previous.iter().map(|key| key.jwk.clone()));
        JwkDocument { keys }
    }

    /// 返回仅含公钥的验签集合。
    pub fn verifying_set(&self) -> VerifyingKeySet {
        let mut keys = Vec::with_capacity(1 + self.previous.len());
        keys.push(self.current.verifying_key());
        keys.extend(self.previous.iter().map(SigningKey::verifying_key));
        VerifyingKeySet { keys }
    }

    /// 返回本密钥集暴露的全部算法列表（去重，用于 Discovery 文档）。
    pub fn algorithms(&self) -> Vec<String> {
        let mut out = vec![self.current.algorithm.as_str().to_owned()];
        for key in &self.previous {
            let alg = key.algorithm.as_str();
            if !out.iter().any(|existing| existing == alg) {
                out.push(alg.to_owned());
            }
        }
        out
    }

    /// 使用当前主密钥签发指定 `typ` 头的 JWT。
    pub fn sign_jwt<T: Serialize>(
        &self,
        typ: &str,
        claims: &T,
    ) -> Result<String, OAuthProviderError> {
        let mut header = Header::new(self.current.algorithm.into_jsonwebtoken());
        header.typ = Some(typ.to_owned());
        header.kid = Some(self.current.kid.clone());
        jwt::encode(&header, claims, &self.current.encoding)
            .map_err(|err| OAuthProviderError::signing_key(err.to_string()))
    }
}
