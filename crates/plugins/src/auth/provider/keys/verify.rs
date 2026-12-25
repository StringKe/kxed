use super::{JwkKey, SigningAlgorithm};
use crate::auth::jwt::crypto::{install_crypto_provider, jsonwebtoken as jwt};
use crate::auth::provider::{OAuthErrorCode, OAuthProviderError};
use jsonwebtoken::{DecodingKey, Header, Validation, decode_header};
use serde::de::DeserializeOwned;
use std::fmt;

/// 仅含公钥的验签条目，供授权服务器验签与资源服务器离线验签复用。
#[derive(Clone)]
pub struct VerifyingKey {
    pub(super) kid: String,
    pub(super) algorithm: SigningAlgorithm,
    pub(super) decoding: DecodingKey,
    pub(super) jwk: JwkKey,
}

impl VerifyingKey {
    /// 返回公开 JWK 表示。
    pub fn jwk(&self) -> &JwkKey {
        &self.jwk
    }
}

impl fmt::Debug for VerifyingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifyingKey")
            .field("kid", &self.kid)
            .field("algorithm", &self.algorithm)
            .finish()
    }
}

/// 本地验签公钥集（支持 `current` + `previous` 多 `kid` 验签，严格执行算法白名单）。
#[derive(Clone, Debug, Default)]
pub struct VerifyingKeySet {
    pub(super) keys: Vec<VerifyingKey>,
}

impl VerifyingKeySet {
    /// 从公钥条目集合构造验签集。
    pub fn new(keys: Vec<VerifyingKey>) -> Self {
        Self { keys }
    }

    /// 验签并解码 JWT；`expected_typ` 非空时强制匹配 `typ` 头（忽略大小写），拒绝 `none` 与非白名单算法。
    pub fn verify_jwt<T: DeserializeOwned>(
        &self,
        token: &str,
        expected_typ: Option<&str>,
    ) -> Result<(Header, T), OAuthProviderError> {
        install_crypto_provider();
        let header = decode_header(token).map_err(|_| {
            OAuthProviderError::protocol(OAuthErrorCode::InvalidToken, "malformed JWT header")
        })?;
        if header.crit.as_ref().is_some_and(|items| !items.is_empty())
            || header.jku.is_some()
            || header.jwk.is_some()
            || header.x5u.is_some()
            || header.x5c.is_some()
        {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "JWT contains disallowed header parameters",
            ));
        }
        let Some(alg) = SigningAlgorithm::from_jsonwebtoken(header.alg) else {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "JWT signing algorithm is not allowed",
            ));
        };
        if let Some(expected) = expected_typ {
            let actual = header.typ.as_deref().unwrap_or_default();
            if !actual.eq_ignore_ascii_case(expected) {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "JWT typ header mismatch",
                ));
            }
        }
        let key = self.select_key(header.kid.as_deref(), alg).ok_or_else(|| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "no matching verification key for JWT kid",
            )
        })?;
        let mut validation = Validation::new(alg.into_jsonwebtoken());
        validation.validate_exp = false;
        validation.validate_nbf = false;
        validation.validate_aud = false;
        validation.required_spec_claims.clear();
        let data = jwt::decode::<T>(token, &key.decoding, &validation).map_err(|_| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "JWT signature verification failed",
            )
        })?;
        Ok((data.header, data.claims))
    }

    fn select_key(&self, kid: Option<&str>, alg: SigningAlgorithm) -> Option<&VerifyingKey> {
        match kid {
            Some(kid) => self
                .keys
                .iter()
                .find(|key| key.kid == kid && key.algorithm == alg),
            None => {
                let mut matched = self.keys.iter().filter(|key| key.algorithm == alg);
                let first = matched.next()?;
                matched.next().is_none().then_some(first)
            }
        }
    }
}
