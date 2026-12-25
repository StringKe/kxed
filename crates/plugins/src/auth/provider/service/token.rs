use super::OAuthProviderService;
use super::authorize::resolve_requested_scopes;
use super::manage::ClientCredentials;
use crate::auth::provider::crypto::{hash_secret, now_unix_secs, parse_scopes, validate_pkce_s256};
use crate::auth::provider::{
    AuthCodeConsumeResult, GRANT_AUTHORIZATION_CODE, GRANT_CLIENT_CREDENTIALS, GRANT_DEVICE_CODE,
    GRANT_REFRESH_TOKEN, OAuthAuditKind, OAuthErrorCode, OAuthProviderError, StoredClient,
    TokenIssueResponse,
};
use serde::{Deserialize, Serialize};

/// `/oauth2/token` 表单请求参数。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct TokenRequest {
    #[serde(default)]
    pub grant_type: String,
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub redirect_uri: Option<String>,
    #[serde(default)]
    pub code_verifier: Option<String>,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub device_code: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub client_id: Option<String>,
    #[serde(default)]
    pub client_secret: Option<String>,
}

/// RFC 9068 JWT Access Token 载荷声明。
#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct JwtAccessTokenClaims {
    pub iss: String,
    pub sub: String,
    pub aud: Vec<String>,
    pub exp: i64,
    pub iat: i64,
    pub jti: String,
    pub client_id: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tid: Option<String>,
}

pub(super) struct IssueBundleParams<'a> {
    pub client: &'a StoredClient,
    pub grant_id: String,
    pub family_id: String,
    pub parent_refresh_hash: Option<String>,
    pub subject: Option<String>,
    pub sid: Option<String>,
    pub scopes: Vec<String>,
    pub nonce: Option<String>,
    pub auth_time: Option<i64>,
    pub acr: Option<String>,
    pub amr: Vec<String>,
    pub tenant: Option<String>,
    pub issue_refresh: bool,
    pub now: i64,
}

impl OAuthProviderService {
    /// 处理 `/oauth2/token` 请求：分发 `authorization_code`、`refresh_token`、`client_credentials` 与 `device_code`。
    pub async fn handle_token(
        &self,
        creds: ClientCredentials,
        req: TokenRequest,
    ) -> Result<TokenIssueResponse, OAuthProviderError> {
        match req.grant_type.as_str() {
            GRANT_AUTHORIZATION_CODE => self.exchange_authorization_code(creds, req).await,
            GRANT_REFRESH_TOKEN => self.exchange_refresh_token(creds, req).await,
            GRANT_CLIENT_CREDENTIALS => self.exchange_client_credentials(creds, req).await,
            GRANT_DEVICE_CODE => self.exchange_device_code(creds, req).await,
            "password" | "implicit" => Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnsupportedGrantType,
                "password and implicit grants are disabled by OAuth 2.1",
            )),
            _ => Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnsupportedGrantType,
                "unsupported grant_type",
            )),
        }
    }

    async fn exchange_authorization_code(
        &self,
        creds: ClientCredentials,
        req: TokenRequest,
    ) -> Result<TokenIssueResponse, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self
            .authenticate_client(
                creds,
                req.client_id.as_deref(),
                req.client_secret.as_deref(),
                false,
            )
            .await?;
        if !client.allows_grant_type(GRANT_AUTHORIZATION_CODE) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnauthorizedClient,
                "client is not authorized for authorization_code grant",
            ));
        }
        let code = req
            .code
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "missing code parameter",
                )
            })?;
        let redirect_uri = req
            .redirect_uri
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "missing redirect_uri parameter",
                )
            })?;
        let verifier = req
            .code_verifier
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "PKCE code_verifier is required",
                )
            })?;
        let code_hash = hash_secret(code);
        let stored = match self.store.consume_auth_code(&code_hash, now).await? {
            AuthCodeConsumeResult::Consumed(record) => *record,
            AuthCodeConsumeResult::Replayed {
                grant_id,
                client_id,
                subject,
            } => {
                self.emit_audit(
                    self.audit_event(OAuthAuditKind::TokenReplayDetected, now)
                        .with_client_id(client_id)
                        .with_subject(subject)
                        .with_detail(format!(
                            "authorization_code replay detected; revoked grant {grant_id}"
                        )),
                );
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "authorization code has already been used",
                ));
            }
            AuthCodeConsumeResult::Expired => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "authorization code has expired",
                ));
            }
            AuthCodeConsumeResult::NotFound => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "invalid authorization code",
                ));
            }
        };
        if stored.client_id != client.client_id || stored.redirect_uri != redirect_uri {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidGrant,
                "authorization code client_id or redirect_uri mismatch",
            ));
        }
        validate_pkce_s256(verifier, &stored.code_challenge)?;
        let scopes = parse_scopes(&stored.scope);
        let issue_refresh = client.allows_grant_type(GRANT_REFRESH_TOKEN)
            && scopes.iter().any(|s| s == "offline_access");
        let response = self
            .issue_token_bundle(IssueBundleParams {
                client: &client,
                grant_id: stored.grant_id,
                family_id: uuid::Uuid::new_v4().to_string(),
                parent_refresh_hash: None,
                subject: Some(stored.subject.clone()),
                sid: stored.sid,
                scopes,
                nonce: stored.nonce,
                auth_time: Some(stored.auth_time),
                acr: stored.acr,
                amr: stored.amr,
                tenant: stored.tenant,
                issue_refresh,
                now,
            })
            .await?;
        self.emit_audit(
            self.audit_event(OAuthAuditKind::TokenIssued, now)
                .with_client_id(client.client_id)
                .with_subject(stored.subject),
        );
        Ok(response)
    }

    async fn exchange_client_credentials(
        &self,
        creds: ClientCredentials,
        req: TokenRequest,
    ) -> Result<TokenIssueResponse, OAuthProviderError> {
        let now = now_unix_secs()?;
        let client = self
            .authenticate_client(
                creds,
                req.client_id.as_deref(),
                req.client_secret.as_deref(),
                true,
            )
            .await?;
        if !client.allows_grant_type(GRANT_CLIENT_CREDENTIALS) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnauthorizedClient,
                "client is not authorized for client_credentials grant",
            ));
        }
        let scopes = resolve_requested_scopes(&client, req.scope.as_deref())?;
        let response = self
            .issue_token_bundle(IssueBundleParams {
                client: &client,
                grant_id: uuid::Uuid::new_v4().to_string(),
                family_id: uuid::Uuid::new_v4().to_string(),
                parent_refresh_hash: None,
                subject: None,
                sid: None,
                scopes,
                nonce: None,
                auth_time: None,
                acr: None,
                amr: Vec::new(),
                tenant: None,
                issue_refresh: false,
                now,
            })
            .await?;
        self.emit_audit(
            self.audit_event(OAuthAuditKind::TokenIssued, now)
                .with_client_id(client.client_id),
        );
        Ok(response)
    }
}
