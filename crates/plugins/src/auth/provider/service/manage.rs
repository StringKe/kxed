use super::token::JwtAccessTokenClaims;
use super::OAuthProviderService;
use crate::auth::provider::crypto::{hash_secret, now_unix_secs, parse_scopes};
use crate::auth::provider::{
    IntrospectionResponse, OAuthAuditKind, OAuthErrorCode, OAuthProviderError, StoredClient,
    StoredTokenKind,
};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::Deserialize;

/// 从 HTTP Basic Auth 头提取出的客户端凭据。
#[derive(Clone, Debug, Default)]
pub struct ClientCredentials {
    pub basic_client_id: Option<String>,
    pub basic_client_secret: Option<String>,
}

impl ClientCredentials {
    /// 从 `Authorization: Basic ...` 请求头解析客户端凭据（按 RFC 6749 §2.3.1 进行表单解码）。
    pub fn from_authorization_header(header: Option<&str>) -> Result<Self, OAuthProviderError> {
        let Some(raw) = header else {
            return Ok(Self::default());
        };
        let Some(encoded) = raw.strip_prefix("Basic ") else {
            return Ok(Self::default());
        };
        let decoded = STANDARD.decode(encoded.trim()).map_err(|_| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClient,
                "malformed Basic Authorization header",
            )
        })?;
        let text = String::from_utf8(decoded).map_err(|_| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClient,
                "non-UTF-8 Basic Authorization header",
            )
        })?;
        let (raw_id, raw_secret) = text.split_once(':').ok_or_else(|| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidClient,
                "Basic Authorization header missing colon separator",
            )
        })?;
        let client_id = percent_decode(raw_id);
        let client_secret = percent_decode(raw_secret);
        Ok(Self {
            basic_client_id: Some(client_id),
            basic_client_secret: Some(client_secret),
        })
    }
}

/// RFC 7009 撤销端点请求参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct RevokeRequest {
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub token_type_hint: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
}

/// RFC 7662 内省端点请求参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct IntrospectRequest {
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub token_type_hint: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
}

impl OAuthProviderService {
    /// 统一校验客户端身份（支持 `client_secret_basic`、`client_secret_post` 与公开客户端 `none`）。
    pub async fn authenticate_client(
        &self,
        creds: ClientCredentials,
        post_client_id: Option<&str>,
        post_client_secret: Option<&str>,
        require_confidential: bool,
    ) -> Result<StoredClient, OAuthProviderError> {
        let (client_id, presented_secret) = match (creds.basic_client_id, post_client_id) {
            (Some(basic_id), Some(post_id)) if basic_id != post_id => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClient,
                    "conflicting client_id in Basic header and form body",
                ));
            }
            (Some(basic_id), _) => (basic_id, creds.basic_client_secret),
            (None, Some(post_id)) if !post_id.is_empty() => {
                (post_id.to_owned(), post_client_secret.map(str::to_owned))
            }
            _ => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClient,
                    "missing client_id",
                ));
            }
        };
        let now = now_unix_secs()?;
        let client = self
            .get_client(&client_id)
            .await?
            .filter(|c| c.is_active)
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClient,
                    "invalid client credentials",
                )
            })?;
        let mut matched_secret_id = None;
        if client.is_confidential || require_confidential {
            if client.effective_secrets().is_empty() {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClient,
                    "confidential client authentication required",
                ));
            }
            let presented = presented_secret.as_deref().ok_or_else(|| {
                OAuthProviderError::protocol(OAuthErrorCode::InvalidClient, "missing client_secret")
            })?;
            let actual_hash = hash_secret(presented);
            let Some(secret_id) = client.match_secret(&actual_hash, now) else {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidClient,
                    "invalid client credentials",
                ));
            };
            matched_secret_id = Some(secret_id);
        }
        let _ = self
            .store
            .touch_client_used(&client.client_id, matched_secret_id.as_deref(), now)
            .await;
        Ok(client)
    }

    /// RFC 7009：撤销 access_token（JWT 或 Opaque）或 refresh_token；未知或已撤销令牌幂等返回成功。
    pub async fn handle_revoke(
        &self,
        creds: ClientCredentials,
        req: RevokeRequest,
    ) -> Result<(), OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self
            .authenticate_client(
                creds,
                req.client_id.as_deref(),
                req.client_secret.as_deref(),
                false,
            )
            .await?;
        if req.token.is_empty() {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "missing token parameter",
            ));
        }
        let lookup_hash = self.resolve_token_lookup_hash(&req.token);
        if let Some(stored) = self.store.find_token(&lookup_hash).await? {
            if stored.client_id != client.client_id {
                return Ok(());
            }
            match stored.token_kind {
                StoredTokenKind::Refresh => {
                    let _ = self.store.revoke_family(&stored.family_id, now).await?;
                }
                StoredTokenKind::AccessJwt | StoredTokenKind::AccessOpaque => {
                    let _ = self.store.revoke_token(&stored.token_hash, now).await?;
                }
            }
            self.emit_audit(
                self.audit_event(OAuthAuditKind::TokenRevoked, now)
                    .with_client_id(client.client_id),
            );
        }
        Ok(())
    }

    /// RFC 7662：内省任意格式令牌（JWT RFC 9068、Opaque Access Token、Refresh Token）。
    pub async fn handle_introspect(
        &self,
        creds: ClientCredentials,
        req: IntrospectRequest,
    ) -> Result<IntrospectionResponse, OAuthProviderError> {
        let now = now_unix_secs()?;
        let caller = self
            .authenticate_client(
                creds,
                req.client_id.as_deref(),
                req.client_secret.as_deref(),
                true,
            )
            .await?;
        if req.token.is_empty() {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "missing token parameter",
            ));
        }
        let lookup_hash = self.resolve_token_lookup_hash(&req.token);
        let Some(stored) = self.store.find_token(&lookup_hash).await? else {
            return Ok(IntrospectionResponse::default());
        };
        if !stored.is_active(now) {
            return Ok(IntrospectionResponse::default());
        }
        if !self
            .get_client(&stored.client_id)
            .await?
            .is_some_and(|c| c.is_active)
        {
            return Ok(IntrospectionResponse::default());
        }
        if let Some(sub) = &stored.subject {
            let scopes = parse_scopes(&stored.scope);
            if self
                .subjects
                .load_subject_claims(sub, &scopes, &stored.client_id)
                .await?
                .is_none()
            {
                return Ok(IntrospectionResponse::default());
            }
        }
        let jti = self
            .keys
            .verifying_set()
            .verify_jwt::<JwtAccessTokenClaims>(&req.token, Some("at+jwt"))
            .ok()
            .map(|(_, claims)| claims.jti);
        self.emit_audit(
            self.audit_event(OAuthAuditKind::TokenIntrospected, now)
                .with_client_id(caller.client_id),
        );
        Ok(IntrospectionResponse {
            active: true,
            scope: (!stored.scope.is_empty()).then_some(stored.scope),
            client_id: Some(stored.client_id),
            token_type: Some(match stored.token_kind {
                StoredTokenKind::Refresh => "refresh_token".to_owned(),
                _ => "Bearer".to_owned(),
            }),
            exp: Some(stored.expires_at),
            iat: Some(stored.issued_at),
            sub: stored.subject,
            aud: (!stored.audience.is_empty()).then_some(stored.audience),
            iss: Some(self.config.issuer.clone()),
            jti,
            tid: stored.tenant,
        })
    }

    /// 统一解析 JWT（提取已验签 `jti` 的哈希）或 Opaque/Refresh 令牌原文的哈希。
    pub(crate) fn resolve_token_lookup_hash(&self, raw_token: &str) -> String {
        if raw_token.matches('.').count() == 2 {
            if let Ok((_, claims)) = self
                .keys
                .verifying_set()
                .verify_jwt::<JwtAccessTokenClaims>(raw_token, Some("at+jwt"))
            {
                return hash_secret(&claims.jti);
            }
        }
        hash_secret(raw_token)
    }
}

fn percent_decode(raw: &str) -> String {
    form_urlencoded::parse(format!("v={raw}").as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| raw.to_owned())
}
