//! 对接 `AuthSessions` 实现 `kxed-livecell` 的 `ApiTokenService`：强制 Cookie 会话鉴权、禁止模拟登录签发、按用户与类型严格隔离吊销，并在操作者审计上下文中触发 `AuthEvent::TokenIssued` / `Revoked`。

use super::session::Installed;
use super::FlyAccounts;
use crate::auth::{
    AuthError, AuthKind, AuthPrincipal, AuthSessionInfo, LoginOptions, LoginPolicy, RevokeScope,
};
use kxed_core::audit::{within_actor, Actor};
use kxed_core::ExposeSecret;
use kxed_livecell::fly::account::{
    is_valid_ability_code, is_valid_api_token_name, validate_issue_request, AbilityOption,
    ApiTokenError, ApiTokenService, ApiTokenSummary, IssueApiTokenRequest, IssuedApiToken,
    MAX_API_TOKEN_ABILITIES, MAX_API_TOKEN_DAYS,
};
use kxed_livecell::Viewer;
use std::collections::HashSet;
use std::sync::Arc;

const SECONDS_PER_DAY: u64 = 86_400;

struct VerifiedCookieSession {
    principal: AuthPrincipal,
    impersonator: Option<String>,
}

impl FlyAccounts {
    /// 启用账户中心 `{base}/tokens` 个人 API Token 自助管理页与服务端能力目录白名单；默认关闭。
    pub fn with_api_tokens(mut self, abilities: impl IntoIterator<Item = AbilityOption>) -> Self {
        let catalog: Arc<[AbilityOption]> = abilities.into_iter().collect();
        self.api_token_abilities = Some(catalog);
        self
    }

    /// 在 `{base}/tokens` 个人令牌页底部追加「AI / MCP 接入指南与提示词」卡片。
    pub fn with_mcp_guide(mut self, guide: kxed_livecell::fly::account::McpGuideConfig) -> Self {
        self.mcp_guide = Some(Arc::new(guide));
        self
    }

    /// 在 `{base}/tokens` 个人令牌页底部追加自定义扩展卡片（按注册顺序渲染）。
    pub fn with_tokens_card(
        mut self,
        title: impl Into<String>,
        html: kxed_livecell::Html,
    ) -> Self {
        self.tokens_extra_cards.push((title.into(), html));
        self
    }

    pub(in crate::livecell::fly) fn mcp_guide(
        &self,
    ) -> Option<&kxed_livecell::fly::account::McpGuideConfig> {
        self.mcp_guide.as_deref()
    }

    pub(in crate::livecell::fly) fn tokens_extra_cards(&self) -> &[(String, kxed_livecell::Html)] {
        &self.tokens_extra_cards
    }

    pub(in crate::livecell::fly) fn api_tokens_catalog(&self) -> Option<&[AbilityOption]> {
        self.api_token_abilities.as_deref()
    }

    pub(in crate::livecell::fly) fn api_tokens_enabled(&self) -> bool {
        self.api_token_abilities.is_some()
            || self
                .installed()
                .ok()
                .is_some_and(|installed| installed.api_tokens_enabled)
    }

    async fn verify_cookie_session(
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
    /// 优先经 `AccountAdmin::find_security_stamp` 读权威安全戳（账号停用或删除时直接 fail-closed 返回 `SignedOut`）；
    /// 若无 `AccountAdmin`（自定义 `AccountService`），回退从该主体活跃会话记录中读取。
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

    fn max_token_days(&self) -> u32 {
        match self.installed() {
            Ok(installed) => {
                let days = installed.token_lifetime.as_secs() / SECONDS_PER_DAY;
                days.clamp(1, u64::from(MAX_API_TOKEN_DAYS)) as u32
            }
            Err(_) => MAX_API_TOKEN_DAYS,
        }
    }
}

impl ApiTokenService for FlyAccounts {
    async fn list(&self, viewer: &Viewer) -> Result<Vec<ApiTokenSummary>, ApiTokenError> {
        let (installed, record) = self.verify_cookie_session(viewer).await?;
        let sessions = installed
            .auth
            .sessions(&record.principal.subject)
            .await
            .map_err(map_auth_error)?;
        Ok(sessions
            .into_iter()
            .filter(|info| info.kind == AuthKind::Token && info.subject == record.principal.subject)
            .map(summary_of)
            .collect())
    }

    async fn issue(
        &self,
        viewer: &Viewer,
        mut request: IssueApiTokenRequest,
    ) -> Result<IssuedApiToken, ApiTokenError> {
        let (installed, record) = self.verify_cookie_session(viewer).await?;
        if viewer.impersonator().is_some()
            || record.impersonator.is_some()
            || record.principal.impersonator().is_some()
        {
            return Err(ApiTokenError::ImpersonationForbidden);
        }
        request.name = request.name.trim().to_owned();
        let max_days = self.max_token_days();
        validate_request(&request, self.api_tokens_catalog(), max_days)?;
        if request.abilities.is_empty() {
            request.abilities.push("*".to_owned());
        }
        let mut principal = AuthPrincipal::new(record.principal.subject.clone());
        if let Some(tenant) = &record.principal.tenant {
            principal = principal.with_tenant(tenant.clone());
        }
        if let Some(stamp) = &record.principal.security_stamp {
            principal = principal.with_security_stamp(stamp.clone());
        }
        let max_secs = installed.token_lifetime.as_secs();
        let requested_secs = u64::from(request.expires_in_days).saturating_mul(SECONDS_PER_DAY);
        let lifetime_secs = requested_secs.min(max_secs).max(1);
        let options = LoginOptions {
            device: request.name.clone(),
            abilities: request.abilities.clone(),
            lifetime_secs: Some(lifetime_secs),
            idle_secs: Some(0),
            policy: LoginPolicy::Concurrent,
            remember: false,
            ip: None,
            user_agent: None,
        };
        let guard = installed.auth.guard().as_str();
        let actor = Actor::new(guard, record.principal.subject.as_str())
            .map_err(|_| ApiTokenError::Denied)?;
        let issued = within_actor(actor, async {
            installed.auth.issue_token(principal, options).await
        })
        .await
        .map_err(map_auth_error)?;
        let summary = summary_of(issued.session);
        tracing::info!(
            target: "kxed::livecell::admin",
            guard,
            subject = %record.principal.subject,
            tenant = ?record.principal.tenant,
            token_id = %summary.id,
            name = %summary.name,
            abilities = ?summary.abilities,
            operation = "api_token_issued",
            "Fly personal API token issued"
        );
        Ok(IssuedApiToken {
            summary,
            plain_token: issued.token.expose_secret().to_owned(),
        })
    }

    async fn revoke(&self, viewer: &Viewer, token_id: &str) -> Result<(), ApiTokenError> {
        let (installed, record) = self.verify_cookie_session(viewer).await?;
        let auth = &installed.auth;
        let subject = &record.principal.subject;
        let Some(target) = auth.session(token_id).await.map_err(map_auth_error)? else {
            return Err(ApiTokenError::NotFound);
        };
        if target.guard != *auth.guard()
            || target.subject != *subject
            || target.kind != AuthKind::Token
        {
            return Err(ApiTokenError::NotFound);
        }
        let actor = Actor::new(auth.guard().as_str(), subject.as_str())
            .map_err(|_| ApiTokenError::Denied)?;
        let revoked = within_actor(actor, async {
            auth.revoke(subject, RevokeScope::Session(token_id.to_owned()))
                .await
        })
        .await
        .map_err(map_auth_error)?;
        if revoked == 0 {
            return Err(ApiTokenError::NotFound);
        }
        tracing::info!(
            target: "kxed::livecell::admin",
            guard = %auth.guard(),
            subject = %subject,
            token_id = %token_id,
            operation = "api_token_revoked",
            "Fly personal API token revoked"
        );
        Ok(())
    }

    fn max_expiry_days(&self) -> u32 {
        self.max_token_days()
    }
}

fn validate_request(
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

fn summary_of(info: AuthSessionInfo) -> ApiTokenSummary {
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

fn map_auth_error(error: AuthError) -> ApiTokenError {
    match error {
        AuthError::Unauthorized => ApiTokenError::SignedOut,
        AuthError::Invalid => ApiTokenError::Denied,
        AuthError::Capacity => ApiTokenError::LimitReached,
        AuthError::Unavailable => ApiTokenError::Unavailable,
    }
}
