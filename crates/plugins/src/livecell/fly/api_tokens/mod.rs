//! 对接 `AuthSessions` 实现 `kxed-livecell` 的 `ApiTokenService`：强制 Cookie 会话鉴权、禁止模拟登录签发、按用户与类型严格隔离吊销，并在操作者审计上下文中触发 `AuthEvent::TokenIssued` / `Revoked`。

mod verify;

use super::FlyAccounts;
use crate::auth::{AuthKind, AuthPrincipal, LoginOptions, LoginPolicy, RevokeScope};
use kxed_core::audit::{within_actor, Actor};
use kxed_core::ExposeSecret;
use kxed_livecell::fly::account::{
    AbilityOption, ApiTokenError, ApiTokenService, ApiTokenSummary, IssueApiTokenRequest,
    IssuedApiToken, MAX_API_TOKEN_DAYS,
};
use kxed_livecell::Viewer;
use std::sync::Arc;
use verify::{map_auth_error, summary_of, validate_request};

const SECONDS_PER_DAY: u64 = 86_400;

impl FlyAccounts {
    /// 启用账户中心 `{base}/tokens` 个人 API Token 自助管理页与服务端能力目录白名单；默认关闭。
    pub fn with_api_tokens(mut self, abilities: impl IntoIterator<Item = AbilityOption>) -> Self {
        let catalog: Arc<[AbilityOption]> = abilities.into_iter().collect();
        self.api_token_abilities = Some(catalog);
        self
    }

    /// 显式开启个人 API Token「暂停签发」模式：拒绝所有新签发并隐藏表单与接入指南，保留已有令牌查看与吊销。
    pub fn with_token_issuance_paused(mut self, reason: impl Into<String>) -> Self {
        let trimmed = reason.into().trim().to_owned();
        self.token_issuance_paused = Some(Arc::from(trimmed));
        self
    }

    /// 查询当前是否开启「暂停签发」模式及其原因（`Some` 即表示暂停，空串由展示层回退默认说明）。
    pub fn token_issuance_paused_reason(&self) -> Option<&str> {
        self.token_issuance_paused
            .as_deref()
            .or_else(|| self.installed_token_pause.get().map(Arc::as_ref))
    }

    /// 在 `{base}/tokens` 个人令牌页底部追加「AI / MCP 接入指南与提示词」卡片。
    pub fn with_mcp_guide(mut self, guide: kxed_livecell::fly::account::McpGuideConfig) -> Self {
        self.mcp_guide = Some(Arc::new(guide));
        self
    }

    /// 在账户与认证页标准插槽位置注册异步渲染 Hook（默认 `weight = 0`，按注册顺序渲染）。
    pub fn with_render_hook<F, Fut, V>(
        self,
        slot: super::AccountHook,
        scope: kxed_livecell::hooks::HookScope,
        renderer: F,
    ) -> Self
    where
        F: Fn(super::AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Option<V>> + Send + 'static,
        V: kxed_livecell::RenderSsr + Send + 'static,
    {
        self.with_render_hook_weighted(slot, scope, 0, renderer)
    }

    /// 在账户与认证页标准插槽位置注册带权重的异步渲染 Hook（小权重在前，与同步注册表按 `(weight, seq)` 归并）。
    pub fn with_render_hook_weighted<F, Fut, V>(
        mut self,
        slot: super::AccountHook,
        scope: kxed_livecell::hooks::HookScope,
        weight: i32,
        renderer: F,
    ) -> Self
    where
        F: Fn(super::AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = Option<V>> + Send + 'static,
        V: kxed_livecell::RenderSsr + Send + 'static,
    {
        use kxed_livecell::RenderSsrExt;
        self.customizations.push_async_hook(
            slot,
            scope,
            weight,
            Arc::new(move |ctx| {
                let fut = renderer(ctx);
                Box::pin(async move { fut.await.map(|view| view.render_with_assets()) })
            }),
        );
        self
    }

    /// 注册同步 `RenderHookRegistration`（与异步账户钩子按 `(weight, seq)` 归并输出）。
    pub fn with_sync_render_hook(
        mut self,
        registration: kxed_livecell::hooks::RenderHookRegistration,
    ) -> Self {
        self.customizations.push_sync_hook(registration);
        self
    }

    /// 合并一份同步 `RenderHookRegistry` 到账户页渲染管线。
    pub fn with_sync_render_hooks(
        mut self,
        registry: &kxed_livecell::hooks::RenderHookRegistry,
    ) -> Self {
        self.customizations.extend_sync_hooks(registry);
        self
    }

    /// 覆写指定账户/认证页（默认 `OverrideHookMode::ApplyToPageOutcome`：先执行 override，仅返回 `Page` 时再跑 hooks）。
    pub fn with_page_override<F, Fut>(self, kind: super::AccountPageKind, handler: F) -> Self
    where
        F: Fn(super::AccountPageCtx, kxed_livecell::fly::account::AccountPage) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: std::future::Future<Output = super::AccountPageOutcome> + Send + 'static,
    {
        self.with_page_override_with(kind, super::OverrideHookMode::ApplyToPageOutcome, handler)
    }

    /// 覆写指定账户/认证页并显式声明 [`super::OverrideHookMode`]。
    pub fn with_page_override_with<F, Fut>(
        mut self,
        kind: super::AccountPageKind,
        mode: super::OverrideHookMode,
        handler: F,
    ) -> Self
    where
        F: Fn(super::AccountPageCtx, kxed_livecell::fly::account::AccountPage) -> Fut
            + Send
            + Sync
            + 'static,
        Fut: std::future::Future<Output = super::AccountPageOutcome> + Send + 'static,
    {
        self.customizations.set_override(
            kind,
            mode,
            Arc::new(move |ctx, page| Box::pin(handler(ctx, page))),
        );
        self
    }

    pub(in crate::livecell::fly) fn mcp_guide(
        &self,
    ) -> Option<&kxed_livecell::fly::account::McpGuideConfig> {
        self.mcp_guide.as_deref()
    }

    pub(in crate::livecell::fly) fn sync_render_hooks(
        &self,
    ) -> &kxed_livecell::hooks::RenderHookRegistry {
        self.customizations.sync_registry()
    }

    pub(in crate::livecell::fly) async fn customize_page(
        &self,
        kind: super::AccountPageKind,
        viewer: Option<kxed_livecell::Viewer>,
        locale: &str,
        csrf: &str,
        return_to: Option<&str>,
        page: kxed_livecell::fly::account::AccountPage,
    ) -> super::customize::PreparedAccountPage {
        let route_path = super::customize::account_route_path(self.base(), kind);
        let ctx = super::AccountPageCtx::new(
            self.base_arc(),
            viewer,
            locale,
            csrf,
            return_to.map(str::to_owned),
        );
        self.customizations
            .prepare(kind, &route_path, ctx, page)
            .await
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
        if self.token_issuance_paused_reason().is_some() {
            return Err(ApiTokenError::IssuancePaused);
        }
        if viewer.impersonator().is_some()
            || record.impersonator.is_some()
            || record.principal.impersonator().is_some()
        {
            return Err(ApiTokenError::ImpersonationForbidden);
        }
        request.name = request.name.trim().to_owned();
        let max_days = self.max_token_days();
        validate_request(&request, self.api_tokens_catalog(), max_days)?;
        let catalog_empty = self
            .api_tokens_catalog()
            .is_none_or(<[AbilityOption]>::is_empty);
        if catalog_empty && request.abilities.is_empty() {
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
            amr: Vec::new(),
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

    fn token_issuance_paused_reason(&self) -> Option<&str> {
        FlyAccounts::token_issuance_paused_reason(self)
    }
}
