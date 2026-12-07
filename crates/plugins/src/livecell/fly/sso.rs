use super::sso_stateless::{RevocationHook, StatelessSsoClaims};
pub(crate) use super::sso_validate::diagnose_topology;
pub(super) use super::sso_validate::valid_allowed_host;
use super::sso_validate::{
    check_local_only_allowed_hosts, invalid, resolve_host_only_next, valid_cookie_name,
    valid_domain, valid_login_url, valid_namespace,
};
use crate::session::overrides::{
    build_sso_login_redirect, expand_next_with_request_host, resolve_sso_login_url,
    validate_redirect_next, SessionLoginRedirect, SessionOverrides,
};
use axum::http::HeaderMap;
use kxed_core::crypto::AppKey;
use kxed_core::{ConfigError, ExposeSecret, RequestScheme, SecretString};
use serde::Deserialize;
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const DEFAULT_STATELESS_COOKIE_NAME: &str = "kxed_sso";

/// 运行时 SSO 跳转来源严格校验开关钩子：返回 `true` 时强制按 `allowed_redirect_hosts` 白名单校验，
/// 返回 `false` 时放行合法的 `http`/`https` 绝对地址（仍拦截非法协议、userinfo、路径穿越与控制字符）。
pub type SsoStrictOriginCheck = Arc<dyn Fn() -> bool + Send + Sync>;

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
    /// 无状态 SSO Cookie 有效期（秒）；省略时沿用 `auth.stateful.session_lifetime`。
    #[serde(default)]
    pub stateless_ttl_secs: Option<u64>,
    #[serde(skip)]
    pub(crate) revocation_check: Option<RevocationHook>,
    #[serde(skip)]
    pub(crate) strict_origin_check: Option<StrictOriginHook>,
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
        if !self.enabled {
            return Ok(());
        }
        if self
            .cookie_name
            .as_deref()
            .is_some_and(|n| !valid_cookie_name(n))
        {
            return Err(invalid("sso.cookie_name is not a valid cookie name"));
        }
        if self
            .normalized_cookie_domain()
            .as_deref()
            .is_some_and(|d| !valid_domain(d))
        {
            return Err(invalid("sso.cookie_domain is not a valid cookie domain"));
        }
        if self
            .session_namespace
            .as_deref()
            .is_some_and(|ns| !valid_namespace(ns))
        {
            return Err(invalid(
                "sso.session_namespace must be 1..=64 ASCII letters, digits, '_', '-', or '.'",
            ));
        }
        if self
            .login_url
            .as_deref()
            .is_some_and(|u| !valid_login_url(u))
        {
            return Err(invalid(
                "sso.login_url must be a local absolute path or http(s) URL (optionally with {scheme}/{host} placeholders) without userinfo or fragment",
            ));
        }
        for host in &self.allowed_redirect_hosts {
            if !valid_allowed_host(host) {
                return Err(invalid(
                    "sso.allowed_redirect_hosts entries must be valid hostnames or *.domain patterns",
                ));
            }
        }
        if let Some(key) = &self.shared_key {
            AppKey::from_base64(key.expose_secret()).map_err(|_| invalid("sso.shared_key must be valid base64 encoding at least 64 bytes (high-entropy, same format as app.key)"))?;
        } else if self.stateless {
            return Err(invalid("sso.stateless requires sso.shared_key (or sso.cookie_key) with at least 64 bytes base64"));
        }
        if self.stateless_ttl_secs == Some(0) {
            return Err(invalid("sso.stateless_ttl_secs must be greater than 0"));
        }
        Ok(())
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
        if !self.enabled {
            return None;
        }
        let login_redirect = self.login_url.as_ref().map(|url| SessionLoginRedirect {
            local_login_path: local_login_path.to_owned(),
            sso_login_url: url.clone(),
            allowed_redirect_hosts: self.allowed_redirect_hosts.clone(),
            excluded_routes: excluded_routes.to_vec(),
            strict_origin_check: self
                .strict_origin_check
                .as_ref()
                .map(|hook| Arc::clone(&hook.0)),
        });
        if self.stateless {
            return Some(SessionOverrides {
                login_redirect,
                ..SessionOverrides::default()
            });
        }
        Some(SessionOverrides {
            cookie_name: self.cookie_name.clone(),
            cookie_domain: self.normalized_cookie_domain(),
            session_namespace: self.session_namespace.clone(),
            shared_key: self.shared_key.clone(),
            login_redirect,
        })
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
