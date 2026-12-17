mod config;
mod layer;

pub use config::{OAuthResourceConfig, VerifiedAccessToken};
pub use layer::{OAuthBearer, OAuthResourceLayer, OAuthResourceMiddleware};

use super::crypto::{hash_secret, now_unix_secs, parse_scopes};
use super::service::OAuthProviderService;
use super::{
    OAuthErrorCode, OAuthProviderError, OAuthProviderStore, SigningAlgorithm, StoredTokenKind,
    VerifyingKeySet,
};
use crate::auth::oauth::JwksCache;
use crate::http_client::HttpClient;
use serde::Deserialize;
use std::sync::Arc;

/// 资源服务器令牌验证器：支持同进程本地公钥/存储直验与跨进程远程 JWKS 离线验签。
#[derive(Clone)]
pub struct OAuthResourceVerifier {
    config: Arc<OAuthResourceConfig>,
    local_keys: Option<Arc<VerifyingKeySet>>,
    local_store: Option<Arc<dyn OAuthProviderStore>>,
    remote_jwks: Option<(Arc<JwksCache>, HttpClient)>,
}

impl std::fmt::Debug for OAuthResourceVerifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OAuthResourceVerifier")
            .field("issuer", &self.config.issuer)
            .field("audience", &self.config.audience)
            .finish()
    }
}

#[derive(Deserialize)]
struct RawAccessClaims {
    iss: String,
    sub: String,
    aud: RawAud,
    exp: i64,
    #[serde(default)]
    nbf: Option<i64>,
    #[serde(default)]
    jti: Option<String>,
    #[serde(default)]
    client_id: Option<String>,
    #[serde(default)]
    scope: Option<String>,
    #[serde(default)]
    tid: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawAud {
    One(String),
    Many(Vec<String>),
}

impl RawAud {
    fn into_vec(self) -> Vec<String> {
        match self {
            Self::One(s) => vec![s],
            Self::Many(list) => list,
        }
    }
}

impl OAuthResourceVerifier {
    /// 从同进程 [`OAuthProviderService`] 快速构造资源验证器（同时支持 JWT 离线验签、实时撤销核查与 Opaque 查库）。
    pub fn from_service(service: &OAuthProviderService, config: OAuthResourceConfig) -> Self {
        Self {
            config: Arc::new(config),
            local_keys: Some(Arc::new(service.verifying_keys())),
            local_store: Some(Arc::clone(service.store())),
            remote_jwks: None,
        }
    }

    /// 仅使用本地公钥集构造纯无状态 JWT 资源验证器。
    pub fn with_local_keys(config: OAuthResourceConfig, keys: VerifyingKeySet) -> Self {
        Self {
            config: Arc::new(config),
            local_keys: Some(Arc::new(keys)),
            local_store: None,
            remote_jwks: None,
        }
    }

    /// 使用远程 [`JwksCache`] 与 [`HttpClient`] 构造跨进程 JWT 资源验证器。
    pub fn with_remote_jwks(
        config: OAuthResourceConfig,
        jwks: Arc<JwksCache>,
        http: HttpClient,
    ) -> Self {
        Self {
            config: Arc::new(config),
            local_keys: None,
            local_store: None,
            remote_jwks: Some((jwks, http)),
        }
    }

    pub(super) fn resource_metadata_url(&self) -> Option<&str> {
        self.config.resource_metadata_url.as_deref()
    }

    /// 校验原始 Bearer 令牌并执行 `iss`、`aud`、`exp`/`nbf` 与 `required_scopes` 核验。
    pub async fn verify_bearer(
        &self,
        raw_token: &str,
    ) -> Result<VerifiedAccessToken, OAuthProviderError> {
        let now = now_unix_secs()?;
        let verified = if raw_token.matches('.').count() == 2 {
            self.verify_jwt_access_token(raw_token, now).await?
        } else {
            self.verify_opaque_access_token(raw_token, now).await?
        };
        if !verified
            .audiences
            .iter()
            .any(|aud| aud == &self.config.audience)
        {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "access token audience mismatch",
            ));
        }
        for scope in &self.config.required_scopes {
            if !verified.has_scope(scope) {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InsufficientScope,
                    format!("missing required scope `{scope}`"),
                ));
            }
        }
        Ok(verified)
    }

    async fn verify_jwt_access_token(
        &self,
        raw_token: &str,
        now: i64,
    ) -> Result<VerifiedAccessToken, OAuthProviderError> {
        let claims: RawAccessClaims = if let Some(keys) = &self.local_keys {
            keys.verify_jwt::<RawAccessClaims>(raw_token, Some("at+jwt"))?
                .1
        } else if let (Some((jwks, http)), Some(uri)) = (&self.remote_jwks, &self.config.jwks_uri) {
            let header = jsonwebtoken::decode_header(raw_token).map_err(|_| {
                OAuthProviderError::protocol(OAuthErrorCode::InvalidToken, "malformed JWT header")
            })?;
            let Some(alg) = SigningAlgorithm::from_jsonwebtoken(header.alg) else {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "disallowed JWT signing algorithm",
                ));
            };
            if header
                .typ
                .as_deref()
                .is_none_or(|t| !t.eq_ignore_ascii_case("at+jwt"))
            {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "JWT typ must be at+jwt",
                ));
            }
            let key = jwks
                .decoding_key(http, uri, header.kid.as_deref(), alg.into_jsonwebtoken())
                .await
                .map_err(|_| {
                    OAuthProviderError::protocol(
                        OAuthErrorCode::InvalidToken,
                        "unable to resolve remote JWK for token",
                    )
                })?;
            let mut validation = jsonwebtoken::Validation::new(alg.into_jsonwebtoken());
            validation.validate_exp = false;
            validation.validate_nbf = false;
            validation.validate_aud = false;
            validation.required_spec_claims.clear();
            crate::auth::jwt::crypto::jsonwebtoken::decode::<RawAccessClaims>(
                raw_token,
                &key,
                &validation,
            )
            .map_err(|_| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "JWT signature verification failed",
                )
            })?
            .claims
        } else {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "resource verifier has no JWT verification keys configured",
            ));
        };
        if claims.iss != self.config.issuer {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "access token issuer mismatch",
            ));
        }
        let skew = self.config.clock_skew_secs as i64;
        if claims.exp.saturating_add(skew) <= now {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "access token has expired",
            ));
        }
        if claims.nbf.is_some_and(|nbf| nbf.saturating_sub(skew) > now) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "access token is not yet valid",
            ));
        }
        if let (Some(store), Some(jti)) = (&self.local_store, &claims.jti) {
            let hash = hash_secret(jti);
            if let Some(stored) = store.find_token(&hash).await? {
                if !stored.is_active(now) {
                    return Err(OAuthProviderError::protocol(
                        OAuthErrorCode::InvalidToken,
                        "access token has been revoked",
                    ));
                }
            }
        }
        if let (Some(store), Some(cid)) = (&self.local_store, claims.client_id.as_deref()) {
            if !store.find_client(cid).await?.is_some_and(|c| c.is_active) {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "access token client is disabled",
                ));
            }
        }
        Ok(VerifiedAccessToken {
            subject: claims.sub,
            client_id: claims.client_id.unwrap_or_default(),
            scopes: parse_scopes(claims.scope.as_deref().unwrap_or_default()),
            audiences: claims.aud.into_vec(),
            jti: claims.jti,
            tenant: claims.tid,
            exp: claims.exp,
        })
    }

    async fn verify_opaque_access_token(
        &self,
        raw_token: &str,
        now: i64,
    ) -> Result<VerifiedAccessToken, OAuthProviderError> {
        if !self.config.allow_opaque_store_lookup {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "opaque access tokens are not accepted by this resource server",
            ));
        }
        let store = self.local_store.as_ref().ok_or_else(|| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "no token store configured for opaque token verification",
            )
        })?;
        let stored = store
            .find_token(&hash_secret(raw_token))
            .await?
            .filter(|t| t.token_kind == StoredTokenKind::AccessOpaque && t.is_active(now))
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "invalid, expired, or revoked access token",
                )
            })?;
        if !store
            .find_client(&stored.client_id)
            .await?
            .is_some_and(|c| c.is_active)
        {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "access token client is disabled",
            ));
        }
        Ok(VerifiedAccessToken {
            subject: stored.subject.unwrap_or_else(|| stored.client_id.clone()),
            client_id: stored.client_id,
            scopes: parse_scopes(&stored.scope),
            audiences: stored.audience,
            jti: None,
            tenant: stored.tenant,
            exp: stored.expires_at,
        })
    }
}
