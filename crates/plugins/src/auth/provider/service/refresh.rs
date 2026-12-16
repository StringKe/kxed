use super::manage::ClientCredentials;
use super::token::{IssueBundleParams, TokenRequest};
use super::OAuthProviderService;
use crate::auth::provider::crypto::{hash_secret, now_unix_secs, parse_scopes};
use crate::auth::provider::{
    OAuthAuditKind, OAuthErrorCode, OAuthProviderError, RefreshConsumeResult, TokenIssueResponse,
    GRANT_REFRESH_TOKEN,
};

impl OAuthProviderService {
    /// 处理 `grant_type=refresh_token`：原子轮换新令牌，检测到旧令牌重放时吊销整条 `family_id` 链。
    pub(super) async fn exchange_refresh_token(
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
        if !client.allows_grant_type(GRANT_REFRESH_TOKEN) {
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::UnauthorizedClient,
                "client is not authorized for refresh_token grant",
            ));
        }
        let raw_refresh = req
            .refresh_token
            .as_deref()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidRequest,
                    "missing refresh_token parameter",
                )
            })?;
        let token_hash = hash_secret(raw_refresh);
        let previous = match self.store.consume_refresh_token(&token_hash, now).await? {
            RefreshConsumeResult::Consumed(record) => *record,
            RefreshConsumeResult::Replayed {
                family_id,
                client_id,
                subject,
            } => {
                let mut event = self
                    .audit_event(OAuthAuditKind::TokenReplayDetected, now)
                    .with_client_id(client_id)
                    .with_detail(format!(
                        "refresh_token replay detected; revoked token family {family_id}"
                    ));
                if let Some(sub) = subject {
                    event = event.with_subject(sub);
                }
                self.emit_audit(event);
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "refresh token reuse detected; token family revoked",
                ));
            }
            RefreshConsumeResult::Revoked => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "refresh token has been revoked",
                ));
            }
            RefreshConsumeResult::Expired => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "refresh token has expired",
                ));
            }
            RefreshConsumeResult::NotFound => {
                return Err(OAuthProviderError::protocol(
                    OAuthErrorCode::InvalidGrant,
                    "invalid refresh token",
                ));
            }
        };
        if previous.client_id != client.client_id {
            let _ = self.store.revoke_family(&previous.family_id, now).await?;
            return Err(OAuthProviderError::protocol(
                OAuthErrorCode::InvalidGrant,
                "refresh token client_id mismatch",
            ));
        }
        let granted_scopes = parse_scopes(&previous.scope);
        let next_scopes = match req.scope.as_deref().filter(|s| !s.trim().is_empty()) {
            Some(requested_raw) => {
                let requested = parse_scopes(requested_raw);
                for scope in &requested {
                    if !granted_scopes.iter().any(|g| g == scope) {
                        return Err(OAuthProviderError::protocol(
                            OAuthErrorCode::InvalidScope,
                            "requested scope exceeds original grant",
                        ));
                    }
                }
                requested
            }
            None => granted_scopes,
        };
        let response = self
            .issue_token_bundle(IssueBundleParams {
                client: &client,
                grant_id: previous.grant_id,
                family_id: previous.family_id,
                parent_refresh_hash: Some(previous.token_hash),
                subject: previous.subject.clone(),
                sid: previous.sid,
                scopes: next_scopes,
                nonce: None,
                auth_time: previous.auth_time,
                acr: previous.acr,
                amr: previous.amr,
                tenant: previous.tenant,
                issue_refresh: true,
                now,
            })
            .await?;
        let mut event = self
            .audit_event(OAuthAuditKind::TokenRefreshed, now)
            .with_client_id(client.client_id);
        if let Some(sub) = previous.subject {
            event = event.with_subject(sub);
        }
        self.emit_audit(event);
        Ok(response)
    }
}
