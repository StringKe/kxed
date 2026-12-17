use super::OAuthProviderService;
use crate::auth::provider::crypto::{compute_at_hash, now_unix_secs, parse_scopes};
use crate::auth::provider::{
    OAuthErrorCode, OAuthProviderError, StoredClient, StoredTokenKind, SubjectClaims,
};
use serde_json::{Map, Value};

impl OAuthProviderService {
    /// 签发标准 OIDC ID Token（含 `iss`/`sub`/`aud`/`exp`/`iat`/`auth_time`/`nonce`/`sid`/`acr`/`amr`/`at_hash`/`tid` 与按 scope 裁剪的用户声明）。
    #[allow(clippy::too_many_arguments)]
    pub(super) async fn sign_id_token(
        &self,
        client: &StoredClient,
        subject: &str,
        sid: Option<&str>,
        scopes: &[String],
        nonce: Option<&str>,
        auth_time: i64,
        acr: Option<&str>,
        amr: &[String],
        tenant: Option<&str>,
        access_token: &str,
        now: i64,
    ) -> Result<String, OAuthProviderError> {
        let profile = self
            .subjects
            .load_subject_claims(subject, scopes, &client.client_id)
            .await?
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::AccessDenied,
                    "subject is disabled or no longer active",
                )
            })?;
        let filtered = profile
            .filtered_by_scopes(scopes)
            .filtered_by_allowed_claims(&client.allowed_claims);
        let mut claims = match serde_json::to_value(&filtered)
            .map_err(|err| OAuthProviderError::internal(err.to_string()))?
        {
            Value::Object(map) => map,
            _ => Map::new(),
        };
        let exp = now.saturating_add(self.config.id_token_lifetime.as_secs() as i64);
        claims.insert("iss".to_owned(), Value::String(self.config.issuer.clone()));
        claims.insert("sub".to_owned(), Value::String(subject.to_owned()));
        claims.insert("aud".to_owned(), Value::String(client.client_id.clone()));
        claims.insert("exp".to_owned(), Value::Number(exp.into()));
        claims.insert("iat".to_owned(), Value::Number(now.into()));
        claims.insert("auth_time".to_owned(), Value::Number(auth_time.into()));
        claims.insert(
            "at_hash".to_owned(),
            Value::String(compute_at_hash(access_token)),
        );
        if let Some(nonce) = nonce.filter(|n| !n.is_empty()) {
            claims.insert("nonce".to_owned(), Value::String(nonce.to_owned()));
        }
        if let Some(sid) = sid.filter(|s| !s.is_empty()) {
            claims.insert("sid".to_owned(), Value::String(sid.to_owned()));
        }
        if let Some(acr) = acr.filter(|a| !a.is_empty()) {
            claims.insert("acr".to_owned(), Value::String(acr.to_owned()));
        }
        if !amr.is_empty() {
            claims.insert(
                "amr".to_owned(),
                Value::Array(amr.iter().cloned().map(Value::String).collect()),
            );
        }
        if let Some(tid) = tenant.filter(|t| !t.is_empty()) {
            claims.insert("tid".to_owned(), Value::String(tid.to_owned()));
        }
        self.keys.sign_jwt("JWT", &claims)
    }

    /// 处理 `/oauth2/userinfo`：校验含 `openid` scope 的有效 Access Token，并实时拉取最新主体声明。
    pub async fn handle_userinfo(
        &self,
        bearer_token: &str,
    ) -> Result<SubjectClaims, OAuthProviderError> {
        let now = now_unix_secs()?;
        let lookup_hash = self.resolve_token_lookup_hash(bearer_token);
        let stored = self
            .store
            .find_token(&lookup_hash)
            .await?
            .filter(|t| t.token_kind != StoredTokenKind::Refresh && t.is_active(now))
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "access token is missing, expired, or revoked",
                )
            })?;
        let client = self
            .get_client(&stored.client_id)
            .await?
            .filter(|c| c.is_active)
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "client is disabled or unknown",
                )
            })?;
        let scopes = parse_scopes(&stored.scope);
        if !scopes.iter().any(|s| s == "openid") {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InsufficientScope,
                "openid scope is required for userinfo endpoint",
            ));
        }
        let subject = stored.subject.as_deref().ok_or_else(|| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidToken,
                "client credentials token cannot access userinfo",
            )
        })?;
        let claims = self
            .subjects
            .load_subject_claims(subject, &scopes, &stored.client_id)
            .await?
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidToken,
                    "subject is disabled or inactive",
                )
            })?;
        Ok(claims
            .filtered_by_scopes(&scopes)
            .filtered_by_allowed_claims(&client.allowed_claims))
    }
}
