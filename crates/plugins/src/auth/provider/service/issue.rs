use super::OAuthProviderService;
use super::token::{IssueBundleParams, JwtAccessTokenClaims};
use crate::auth::provider::crypto::{generate_token, hash_secret};
use crate::auth::provider::{
    AccessTokenFormat, OAuthProviderError, StoredToken, StoredTokenKind, TokenIssueResponse,
};

impl OAuthProviderService {
    /// 统一签发并持久化 Access Token（JWT RFC 9068 或 Opaque）、可选 Refresh Token 与可选 OIDC ID Token。
    pub(super) async fn issue_token_bundle(
        &self,
        params: IssueBundleParams<'_>,
    ) -> Result<TokenIssueResponse, OAuthProviderError> {
        let format = params
            .client
            .access_token_format
            .unwrap_or(self.config.access_token_format);
        let scope_str = params.scopes.join(" ");
        let access_ttl = self.config.access_token_lifetime.as_secs() as i64;
        let access_exp = params.now.saturating_add(access_ttl);
        let audiences = if params.client.audiences.is_empty() {
            vec![params.client.client_id.clone()]
        } else {
            params.client.audiences.clone()
        };
        let (access_token, token_hash, token_kind) = match format {
            AccessTokenFormat::Jwt => {
                let jti = uuid::Uuid::new_v4().to_string();
                let claims = JwtAccessTokenClaims {
                    iss: self.config.issuer.clone(),
                    sub: params
                        .subject
                        .clone()
                        .unwrap_or_else(|| params.client.client_id.clone()),
                    aud: audiences.clone(),
                    exp: access_exp,
                    iat: params.now,
                    jti: jti.clone(),
                    client_id: params.client.client_id.clone(),
                    scope: scope_str.clone(),
                    sid: params.sid.clone(),
                    tid: params.tenant.clone(),
                };
                let jwt = self.keys.sign_jwt("at+jwt", &claims)?;
                (jwt, hash_secret(&jti), StoredTokenKind::AccessJwt)
            }
            AccessTokenFormat::Opaque => {
                let raw = generate_token("kxat_")?;
                let digest = hash_secret(&raw);
                (raw, digest, StoredTokenKind::AccessOpaque)
            }
        };
        self.store
            .save_token(StoredToken {
                token_hash,
                token_kind,
                grant_id: params.grant_id.clone(),
                family_id: params.family_id.clone(),
                parent_token_hash: None,
                client_id: params.client.client_id.clone(),
                subject: params.subject.clone(),
                sid: params.sid.clone(),
                scope: scope_str.clone(),
                audience: audiences.clone(),
                auth_time: params.auth_time,
                acr: params.acr.clone(),
                amr: params.amr.clone(),
                tenant: params.tenant.clone(),
                issued_at: params.now,
                expires_at: access_exp,
                consumed_at: None,
                revoked_at: None,
            })
            .await?;
        let refresh_token = if params.issue_refresh {
            let raw = generate_token("kxrt_")?;
            let refresh_exp = params
                .now
                .saturating_add(self.config.refresh_token_lifetime.as_secs() as i64);
            self.store
                .save_token(StoredToken {
                    token_hash: hash_secret(&raw),
                    token_kind: StoredTokenKind::Refresh,
                    grant_id: params.grant_id,
                    family_id: params.family_id,
                    parent_token_hash: params.parent_refresh_hash,
                    client_id: params.client.client_id.clone(),
                    subject: params.subject.clone(),
                    sid: params.sid.clone(),
                    scope: scope_str.clone(),
                    audience: audiences,
                    auth_time: params.auth_time,
                    acr: params.acr.clone(),
                    amr: params.amr.clone(),
                    tenant: params.tenant.clone(),
                    issued_at: params.now,
                    expires_at: refresh_exp,
                    consumed_at: None,
                    revoked_at: None,
                })
                .await?;
            Some(raw)
        } else {
            None
        };
        let id_token = if params.subject.is_some() && params.scopes.iter().any(|s| s == "openid") {
            Some(
                self.sign_id_token(
                    params.client,
                    params.subject.as_deref().unwrap_or_default(),
                    params.sid.as_deref(),
                    &params.scopes,
                    params.nonce.as_deref(),
                    params.auth_time.unwrap_or(params.now),
                    params.acr.as_deref(),
                    &params.amr,
                    params.tenant.as_deref(),
                    &access_token,
                    params.now,
                )
                .await?,
            )
        } else {
            None
        };
        Ok(TokenIssueResponse {
            access_token,
            token_type: "Bearer".to_owned(),
            expires_in: access_ttl,
            scope: (!scope_str.is_empty()).then_some(scope_str),
            refresh_token,
            id_token,
        })
    }
}
