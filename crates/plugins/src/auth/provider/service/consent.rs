use super::authorize::{
    build_code_redirect, build_error_redirect, AuthorizeDecision, ConsentChallenge, ConsentDecision,
};
use super::OAuthProviderService;
use crate::auth::provider::crypto::{
    generate_token, hash_secret, now_unix_secs, verify_csrf_payload,
};
use crate::auth::provider::{
    AuthenticatedSubject, ClientAccessDecision, OAuthAuditKind, OAuthErrorCode, OAuthProviderError,
    StoredAuthCode, StoredClient, StoredConsent,
};
use serde_json::Value;

impl OAuthProviderService {
    /// 处理 `/oauth2/consent` POST 表单提交：校验绑定当前主体的防 CSRF 挑战，批准签发 code 或拒绝回跳。
    pub async fn handle_consent(
        &self,
        decision: ConsentDecision,
        subject: Option<AuthenticatedSubject>,
    ) -> Result<AuthorizeDecision, OAuthProviderError> {
        let now = now_unix_secs()?;
        let Some(subject) = subject else {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::AccessDenied,
                description: "authentication session expired before consent submission".to_owned(),
            });
        };
        let payload = verify_csrf_payload(self.csrf_secret.as_slice(), &decision.csrf_token)?;
        let challenge: ConsentChallenge = serde_json::from_slice(&payload).map_err(|_| {
            OAuthProviderError::protocol(
                OAuthErrorCode::InvalidRequest,
                "invalid consent challenge",
            )
        })?;
        if challenge.expires_at <= now || challenge.subject != subject.subject {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::AccessDenied,
                description: "consent challenge expired or subject mismatch".to_owned(),
            });
        }
        let Some(client) = self.get_client(&challenge.client_id).await? else {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::InvalidClient,
                description: "unknown client_id".to_owned(),
            });
        };
        if !client.is_active {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::UnauthorizedClient,
                description: "client is disabled".to_owned(),
            });
        }
        if !client.allows_redirect_uri(&challenge.redirect_uri) {
            return Ok(AuthorizeDecision::DirectError {
                code: OAuthErrorCode::InvalidRedirectUri,
                description: "redirect_uri no longer registered".to_owned(),
            });
        }
        if decision.decision != "approve" {
            self.emit_audit(
                self.audit_event(OAuthAuditKind::AuthorizeDenied, now)
                    .with_client_id(client.client_id)
                    .with_subject(subject.subject),
            );
            return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                &challenge.redirect_uri,
                OAuthErrorCode::AccessDenied,
                "the resource owner denied the request",
                challenge.state.as_deref(),
            )));
        }
        if let ClientAccessDecision::Deny {
            description,
            direct_error,
        } = self
            .subjects
            .check_client_access(&subject, &client.client_id, &challenge.scopes)
            .await?
        {
            let mut event = self
                .audit_event(OAuthAuditKind::AuthorizeDenied, now)
                .with_client_id(client.client_id.clone())
                .with_subject(subject.subject.clone())
                .with_detail(description.clone())
                .with_metadata("reason", Value::String("client_access_denied".to_owned()));
            if let Some(sid) = &subject.sid {
                event = event.with_sid(sid.clone());
            }
            self.emit_audit(event);
            if direct_error {
                return Ok(AuthorizeDecision::DirectError {
                    code: OAuthErrorCode::AccessDenied,
                    description,
                });
            }
            return Ok(AuthorizeDecision::Redirect(build_error_redirect(
                &challenge.redirect_uri,
                OAuthErrorCode::AccessDenied,
                &description,
                challenge.state.as_deref(),
            )));
        }
        let existing = self
            .store
            .find_consent(&subject.subject, &client.client_id)
            .await?;
        let mut merged = existing.map(|c| c.granted_scopes).unwrap_or_default();
        for scope in &challenge.scopes {
            if !merged.iter().any(|item| item == scope) {
                merged.push(scope.clone());
            }
        }
        self.store
            .save_consent(StoredConsent {
                subject: subject.subject.clone(),
                client_id: client.client_id.clone(),
                granted_scopes: merged,
                updated_at: now,
                revoked_at: None,
            })
            .await?;
        let redirect = self
            .issue_authorization_code(
                &client,
                &subject,
                &challenge.redirect_uri,
                &challenge.scopes,
                &challenge.code_challenge,
                challenge.nonce,
                challenge.state.as_deref(),
                now,
            )
            .await?;
        Ok(AuthorizeDecision::Redirect(redirect))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn issue_authorization_code(
        &self,
        client: &StoredClient,
        subject: &AuthenticatedSubject,
        redirect_uri: &str,
        scopes: &[String],
        code_challenge: &str,
        nonce: Option<String>,
        state: Option<&str>,
        now: i64,
    ) -> Result<String, OAuthProviderError> {
        let code = generate_token("kxac_")?;
        let grant_id = uuid::Uuid::new_v4().to_string();
        let record = StoredAuthCode {
            code_hash: hash_secret(&code),
            grant_id,
            client_id: client.client_id.clone(),
            subject: subject.subject.clone(),
            sid: subject.sid.clone(),
            redirect_uri: redirect_uri.to_owned(),
            scope: scopes.join(" "),
            code_challenge: code_challenge.to_owned(),
            code_challenge_method: "S256".to_owned(),
            nonce,
            auth_time: subject.auth_time,
            acr: subject.acr.clone(),
            amr: subject.amr.clone(),
            tenant: subject.tenant.clone(),
            expires_at: now.saturating_add(self.config.code_lifetime.as_secs() as i64),
            consumed_at: None,
        };
        self.store.save_auth_code(record).await?;
        self.emit_audit(
            self.audit_event(OAuthAuditKind::AuthorizeIssued, now)
                .with_client_id(client.client_id.clone())
                .with_subject(subject.subject.clone()),
        );
        Ok(build_code_redirect(redirect_uri, &code, state))
    }
}
