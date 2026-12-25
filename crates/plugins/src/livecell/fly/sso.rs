use super::sso_revocation::FlySsoRevocationConfig;
use super::sso_stateless::{RevocationHook, StatelessSsoClaims};
pub(crate) use super::sso_validate::diagnose_topology;
pub(super) use super::sso_validate::valid_allowed_host;
use super::sso_validate::{
    check_local_only_allowed_hosts, resolve_host_only_next, to_session_overrides,
    validate_sso_config,
};
use crate::session::overrides::{
    SessionOverrides, build_sso_login_redirect, expand_next_with_request_host,
    resolve_sso_login_url, validate_redirect_next,
};
use kxed_core::http::HeaderMap;
use kxed_core::{ConfigError, RequestScheme, SecretString};
use serde::Deserialize;
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_STATELESS_COOKIE_NAME: &str = "kxed_sso";

/// 运行时 SSO 跳转来源严格校验开关钩子：返回 `true` 时强制按 `allowed_redirect_hosts` 白名单校验，
/// 返回 `false` 时放行合法的 `http`/`https` 绝对地址（仍拦截非法协议、userinfo、路径穿越与控制字符）。
pub type SsoStrictOriginCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// 单会话登出/踢出时的异步回调钩子（例如联动 OIDC Back-Channel Logout）。
pub type SsoSessionRevokedHook = Arc<dyn Fn(String, String) + Send + Sync>;

#[derive(Clone)]
pub(crate) struct SessionRevokedHook(pub(crate) SsoSessionRevokedHook);

impl fmt::Debug for SessionRevokedHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<session_revoked_hook>")
    }
}

#[derive(Clone)]
pub(crate) struct StrictOriginHook(pub(crate) SsoStrictOriginCheck);

impl fmt::Debug for StrictOriginHook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<strict_origin_check>")
    }
}

/// Fly 跨应用统一登录态（SSO）配置，挂载在 `[fly.accounts.sso]`，也可经 `with_sso` 传入。
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct FlySsoConfig {
    /// 是否启用跨应用统一登录态；关闭时保持各应用按 `app.slug` 隔离。
    pub enabled: bool,
    /// 跨应用统一的精确 Session Cookie 名，显式覆盖各应用 `app.slug` 前缀。
    pub cookie_name: Option<String>,
    /// 跨子域共享的 Cookie `Domain`（支持 `.example.com` 或 `example.com`）；同域反代下留空走 host-only。
    pub cookie_domain: Option<String>,
    /// 共享 Redis / SQL 数据库会话时覆盖各应用 `app.slug` 的统一命名空间。
    pub session_namespace: Option<String>,
    /// 子站未登录时 302 跳转至总台的登录页地址，跳转时自动附带校验过的 `next` 参数。
    pub login_url: Option<String>,
    /// 允许作为 `next` 跨站回跳目标的主机白名单（支持精确主机名或 `*.example.com` 子域通配）。
    pub allowed_redirect_hosts: Vec<String>,
    /// 跨应用共享 AEAD Cookie-Session / 签名密钥（标准 Base64，>= 64 字节，与 `app.key` 同格式），与各应用 `app.key` 解耦；兼容别名 `cookie_key`。
    #[serde(alias = "cookie_key")]
    pub shared_key: Option<SecretString>,
    /// 是否启用无状态自包含 AEAD 签名 Cookie SSO：子应用无需共享 Hub 数据库或 Redis，直接验签构建 `Viewer` 与 `ViewerProfile`。
    #[serde(default)]
    pub stateless: bool,
    /// 无状态 SSO Cookie 固定有效期兼容项（秒）；仅设置该项且未设置滑动续期项时同时作为空闲与绝对上限。
    #[serde(default)]
    pub stateless_ttl_secs: Option<u64>,
    /// 无状态 SSO Cookie 滑动续期空闲超时（秒）；省略时默认 7 天（604800 秒）。
    #[serde(default)]
    pub stateless_idle_ttl_secs: Option<u64>,
    /// 无状态 SSO Cookie 绝对最长生命周期（秒，从首次登录起算）；省略时默认 30 天（2592000 秒）。
    #[serde(default)]
    pub stateless_max_lifetime_secs: Option<u64>,
    /// 无状态 SSO 主体的 Cedar 实体类型（如 `"Employee"`）；省略时回退 `auth.principal_type`、Cookie 载荷或 guard 名。
    #[serde(default)]
    pub principal_type: Option<String>,
    /// 无状态 SSO 跨应用退出与吊销校验配置（`[fly.accounts.sso.revocation]`）。
    #[serde(default)]
    pub revocation: FlySsoRevocationConfig,
    #[serde(skip)]
    pub(crate) revocation_check: Option<RevocationHook>,
    #[serde(skip)]
    pub(crate) strict_origin_check: Option<StrictOriginHook>,
    #[serde(skip)]
    pub(crate) session_revoked_hook: Option<SessionRevokedHook>,
}

impl FlySsoConfig {
    /// 构造已启用状态的 `FlySsoConfig`，便于链式配置。
    pub fn enabled() -> Self {
        Self {
            enabled: true,
            ..Self::default()
        }
    }

    pub fn with_cookie_name(mut self, name: impl Into<String>) -> Self {
        self.cookie_name = Some(name.into());
        self
    }

    pub fn with_cookie_domain(mut self, domain: impl Into<String>) -> Self {
        self.cookie_domain = Some(domain.into());
        self
    }

    pub fn with_session_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.session_namespace = Some(namespace.into());
        self
    }

    pub fn with_login_url(mut self, url: impl Into<String>) -> Self {
        self.login_url = Some(url.into());
        self
    }

    pub fn with_allowed_redirect_hosts(
        mut self,
        hosts: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.allowed_redirect_hosts = hosts.into_iter().map(Into::into).collect();
        self
    }

    pub fn with_shared_key(mut self, key: SecretString) -> Self {
        self.shared_key = Some(key);
        self
    }

    /// `with_shared_key` 别名：设置跨应用 AEAD 加密 Cookie 密钥。
    pub fn with_cookie_key(self, key: SecretString) -> Self {
        self.with_shared_key(key)
    }

    /// 启用或关闭无状态自包含 AEAD 加密 Cookie SSO 模式（零共享库、零额外中间件）。
    pub fn with_stateless(mut self, enabled: bool) -> Self {
        self.stateless = enabled;
        self
    }

    /// 设置无状态 SSO Cookie 有效期。
    pub fn with_stateless_ttl(mut self, ttl: Duration) -> Self {
        self.stateless_ttl_secs = Some(ttl.as_secs());
        self
    }

    /// 设置无状态 SSO Cookie 滑动续期空闲超时（默认 7 天）。
    pub fn with_stateless_idle_ttl(mut self, ttl: Duration) -> Self {
        self.stateless_idle_ttl_secs = Some(ttl.as_secs());
        self
    }

    /// 设置无状态 SSO Cookie 绝对最长生命周期（默认 30 天）。
    pub fn with_stateless_max_lifetime(mut self, lifetime: Duration) -> Self {
        self.stateless_max_lifetime_secs = Some(lifetime.as_secs());
        self
    }

    /// 解析生效的无状态 SSO `(idle_ttl, max_lifetime)`。
    pub(crate) fn effective_stateless_window(&self) -> (Duration, Duration) {
        super::sso_stateless::sliding::effective_stateless_window(
            self.stateless_ttl_secs,
            self.stateless_idle_ttl_secs,
            self.stateless_max_lifetime_secs,
        )
    }

    /// 指定无状态 SSO 主体的 Cedar 实体类型（如 `"Employee"`）。
    pub fn with_principal_type(mut self, principal_type: impl Into<String>) -> Self {
        self.principal_type = Some(principal_type.into());
        self
    }

    /// 配置无状态 SSO 跨应用退出与吊销校验策略（默认 `mode = "auto"`, `cache_ttl_secs = 15`, `fail_closed`）。
    pub fn with_revocation(mut self, revocation: FlySsoRevocationConfig) -> Self {
        self.revocation = revocation;
        self
    }

    /// 注册无状态 SSO 票据撤销检查钩子（返回 `true` 表示已撤销，拒绝放行）。
    pub fn with_revocation_check<F, Fut>(mut self, check: F) -> Self
    where
        F: Fn(&StatelessSsoClaims) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = bool> + Send + 'static,
    {
        self.revocation_check = Some(RevocationHook(Arc::new(move |claims| {
            Box::pin(check(claims))
        })));
        self
    }

    /// 注册运行时动态来源白名单校验开关钩子（例如联动 Feature Flag `sso_strict_origin`）：
    /// 返回 `true` 时严格按 `allowed_redirect_hosts` 白名单校验，返回 `false` 时放行合法的 `http`/`https` 绝对跳转地址，无需重启即可即时切换；未注册时默认严格校验。
    pub fn with_strict_origin_check<F>(mut self, check: F) -> Self
    where
        F: Fn() -> bool + Send + Sync + 'static,
    {
        self.strict_origin_check = Some(StrictOriginHook(Arc::new(check)));
        self
    }

    /// 注册单会话登出或踢出时的同步触发钩子（如联动 OIDC Back-Channel Logout，钩子内可 `tokio::spawn` 异步派发）。
    pub fn with_session_revoked_hook<F>(mut self, hook: F) -> Self
    where
        F: Fn(String, String) + Send + Sync + 'static,
    {
        self.session_revoked_hook = Some(SessionRevokedHook(Arc::new(hook)));
        self
    }

    pub(crate) fn trigger_session_revoked(&self, user_id: &str, session_id: &str) {
        if let Some(hook) = &self.session_revoked_hook {
            (hook.0)(user_id.to_owned(), session_id.to_owned());
        }
    }

    /// 查询当前时刻是否启用严格的 `allowed_redirect_hosts` 来源白名单校验（未注册钩子时默认 `true`）。
    pub fn is_strict_origin_check(&self) -> bool {
        self.strict_origin_check
            .as_ref()
            .is_none_or(|hook| (hook.0)())
    }

    pub fn effective_cookie_name(&self) -> &str {
        self.cookie_name
            .as_deref()
            .unwrap_or(DEFAULT_STATELESS_COOKIE_NAME)
    }

    pub(crate) fn normalized_cookie_domain(&self) -> Option<String> {
        self.cookie_domain
            .as_deref()
            .map(|d| d.strip_prefix('.').unwrap_or(d).to_owned())
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        self.revocation.validate()?;
        validate_sso_config(self)
    }

    pub(crate) fn validate_for_environment(&self, environment: &str) -> Result<(), ConfigError> {
        self.validate()?;
        check_local_only_allowed_hosts(self.enabled, &self.allowed_redirect_hosts, environment)
    }

    pub(crate) fn to_session_overrides(
        &self,
        local_login_path: &str,
        excluded_routes: &[String],
    ) -> Option<SessionOverrides> {
        to_session_overrides(self, local_login_path, excluded_routes)
    }

    pub(crate) fn validate_next(&self, raw: &str, excluded_routes: &[&str]) -> Option<String> {
        validate_redirect_next(
            raw,
            &self.allowed_redirect_hosts,
            excluded_routes,
            self.is_strict_origin_check(),
        )
    }

    pub(crate) fn expand_next(
        &self,
        next: &str,
        headers: &HeaderMap,
        scheme: Option<RequestScheme>,
    ) -> String {
        let Some(login_url) = self.login_url.as_deref() else {
            return next.to_owned();
        };
        let effective_url = self
            .resolve_login_url(headers, scheme)
            .unwrap_or_else(|| login_url.to_owned());
        expand_next_with_request_host(
            next,
            &effective_url,
            &self.allowed_redirect_hosts,
            headers,
            scheme,
            self.is_strict_origin_check(),
        )
    }

    pub(crate) fn resolve_login_url(
        &self,
        headers: &HeaderMap,
        scheme: Option<RequestScheme>,
    ) -> Option<String> {
        resolve_sso_login_url(
            self.login_url.as_deref()?,
            &self.allowed_redirect_hosts,
            headers,
            scheme,
            self.is_strict_origin_check(),
        )
    }

    pub(crate) fn login_redirect_url(
        &self,
        next: Option<&str>,
        headers: &HeaderMap,
        scheme: Option<RequestScheme>,
    ) -> Option<String> {
        self.resolve_login_url(headers, scheme)
            .map(|url| build_sso_login_redirect(&url, next))
    }

    pub(crate) fn resolve_host_only_next(
        &self,
        next: &str,
        headers: &HeaderMap,
        excluded_routes: &[&str],
    ) -> Option<String> {
        resolve_host_only_next(
            self.cookie_domain.as_deref(),
            &self.allowed_redirect_hosts,
            self.is_strict_origin_check(),
            next,
            headers,
            excluded_routes,
        )
    }

    /// 返回应自动纳入 CSP `form-action` 的 SSO 来源列表（未启用时为空）。
    pub fn form_action_origins(&self) -> Vec<String> {
        super::sso_csp::form_action_origins(self)
    }

    /// 将当前 SSO 允许的来源并入 CSP 策略的 `form-action` 指令（不放开任意域）。
    pub fn apply_form_action_csp(&self, policy: &str) -> String {
        super::sso_csp::extend_form_action(policy, &self.form_action_origins())
    }
}
