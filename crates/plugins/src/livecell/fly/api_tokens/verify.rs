use crate::auth::{AuthError, AuthKind, AuthPrincipal, AuthSessionInfo};
use crate::livecell::fly::session::Installed;
use crate::livecell::fly::FlyAccounts;
use kxed_livecell::fly::account::{
    is_valid_ability_code, is_valid_api_token_name, validate_issue_request, AbilityOption,
    ApiTokenError, ApiTokenSummary, IssueApiTokenRequest, MAX_API_TOKEN_ABILITIES,
};
use kxed_livecell::Viewer;
use std::collections::HashSet;
use std::sync::Arc;

pub(super) struct VerifiedCookieSession {
    pub(super) principal: AuthPrincipal,
    pub(super) impersonator: Option<String>,
}

impl FlyAccounts {
    pub(super) async fn verify_cookie_session(
        &self,
        viewer: &Viewer,
    ) -> Result<(Arc<Installed>, VerifiedCookieSession), ApiTokenError> {
        let Some(subject) = viewer.subject() else {
            return Err(ApiTokenError::SignedOut);
        };
        let installed = self.installed().map_err(|_| ApiTokenError::Unavailable)?;
        let auth = &installed.auth;
        if let Some(session_id) = viewer.auth_session() {
            if viewer.guard() != Some(auth.guard().as_str()) {
                return Err(ApiTokenError::Denied);
            }
            let info = auth
                .session(session_id)
                .await
                .map_err(map_auth_error)?
                .ok_or(ApiTokenError::SignedOut)?;
            if info.kind != AuthKind::Session
                || info.subject != subject
                || info.tenant.as_deref() != viewer.tenant()
            {
                return Err(ApiTokenError::Denied);
            }
            let record = auth
                .load_record(session_id)
                .await
                .map_err(map_auth_error)?
                .ok_or(ApiTokenError::SignedOut)?;
            if record.info.kind != AuthKind::Session
                || record.principal.subject != subject
                || record.principal.tenant.as_deref() != viewer.tenant()
            {
                return Err(ApiTokenError::Denied);
            }
            return Ok((
                installed,
                VerifiedCookieSession {
                    principal: record.principal,
                    impersonator: record.info.impersonator,
                },
            ));
        }
        if let Some(rt) = installed.stateless_sso.as_ref() {
            if viewer.guard() == Some(rt.guard().as_str())
                && self.is_session_valid(viewer).await.unwrap_or(false)
            {
                let mut principal = AuthPrincipal::new(subject.to_owned());
                if let Some(tenant) = viewer.tenant() {
                    principal = principal.with_tenant(tenant.to_owned());
                }
                let stamp = self.resolve_security_stamp(&installed, subject).await?;
                if let Some(stamp) = stamp {
                    principal = principal.with_security_stamp(stamp);
                }
                return Ok((
                    installed,
                    VerifiedCookieSession {
                        principal,
                        impersonator: viewer.impersonator().map(str::to_owned),
                    },
                ));
            }
        }
        Err(ApiTokenError::Denied)
    }

    /// 为仅凭无状态 SSO Cookie 鉴权的访客解析当前账户的 `security_stamp`：
    /// 优先经 `AccountAdmin::find_security_stamp` 读权威安全戳（停用或删除时 fail-closed 返回 `SignedOut`）；
    /// 若无 `AccountAdmin`，回退从该主体活跃会话记录中读取。
    async fn resolve_security_stamp(
        &self,
        installed: &Installed,
        subject: &str,
    ) -> Result<Option<String>, ApiTokenError> {
        if let Ok(service) = self.service() {
            if let Some(admin) = service.admin_ref() {
                if let Some(user_id) = kxed_livecell::fly::account::account_id(subject) {
                    let found = admin
                        .find_security_stamp(user_id)
                        .await
                        .map_err(|_| ApiTokenError::Unavailable)?;
                    return match found {
                        Some(stamp) => Ok(Some(stamp)),
                        None => Err(ApiTokenError::SignedOut),
                    };
                }
            }
        }
        let sessions = installed
            .auth
            .sessions(subject)
            .await
            .map_err(map_auth_error)?;
        for info in sessions
            .into_iter()
            .filter(|info| info.kind == AuthKind::Session && info.subject == subject)
        {
            if let Some(record) = installed
                .auth
                .load_record(&info.id)
                .await
                .map_err(map_auth_error)?
            {
                if let Some(stamp) = record.principal.security_stamp {
                    return Ok(Some(stamp));
                }
            }
        }
        Ok(None)
    }
}

pub(super) fn validate_request(
    request: &IssueApiTokenRequest,
    catalog: Option<&[AbilityOption]>,
    max_days: u32,
) -> Result<(), ApiTokenError> {
    if let Some(catalog) = catalog {
        return validate_issue_request(request, catalog, max_days);
    }
    if !is_valid_api_token_name(&request.name) {
        return Err(ApiTokenError::InvalidName);
    }
    if request.expires_in_days == 0 || request.expires_in_days > max_days {
        return Err(ApiTokenError::InvalidExpiry);
    }
    if request.abilities.is_empty() {
        return Ok(());
    }
    if request.abilities.len() > MAX_API_TOKEN_ABILITIES {
        return Err(ApiTokenError::InvalidAbilities);
    }
    let mut seen = HashSet::with_capacity(request.abilities.len());
    for ability in &request.abilities {
        if !is_valid_ability_code(ability) || !seen.insert(ability.as_str()) {
            return Err(ApiTokenError::InvalidAbilities);
        }
    }
    Ok(())
}

pub(super) fn summary_of(info: AuthSessionInfo) -> ApiTokenSummary {
    let last_used_at = (info.last_seen_at > info.created_at).then_some(info.last_seen_at);
    ApiTokenSummary {
        id: info.id,
        name: info.device,
        abilities: info.abilities,
        created_at: info.created_at,
        last_used_at,
        expires_at: info.expires_at,
    }
}

pub(super) fn map_auth_error(error: AuthError) -> ApiTokenError {
    match error {
        AuthError::Unauthorized => ApiTokenError::SignedOut,
        AuthError::Invalid => ApiTokenError::Denied,
        AuthError::Capacity => ApiTokenError::LimitReached,
        AuthError::Unavailable => ApiTokenError::Unavailable,
    }
}
