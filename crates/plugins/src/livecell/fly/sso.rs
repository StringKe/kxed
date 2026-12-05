use super::config::FlyAccountConfig;
use super::sso_stateless::{RevocationHook, StatelessSsoClaims};
use crate::session::overrides::{
    build_sso_login_redirect, expand_next_with_request_host, validate_redirect_next,
    SessionLoginRedirect, SessionOverrides,
};
use crate::session::SessionBackendKind;
use axum::http::{HeaderMap, Uri};
use kxed_core::crypto::AppKey;
use kxed_core::{ConfigError, ConfigSection, ExposeSecret, SecretString};
use serde::Deserialize;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

const MAX_COOKIE_NAME_BYTES: usize = 128;
const MAX_COOKIE_DOMAIN_BYTES: usize = 253;
const MAX_NAMESPACE_BYTES: usize = 64;
const MAX_LOGIN_URL_BYTES: usize = 1_024;
const DEFAULT_STATELESS_COOKIE_NAME: &str = "kxed_sso";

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
    /// 跨应用共享 AEAD Cookie-Session / 签名密钥（Base64，>= 32 字节），与各应用 `app.key` 解耦；兼容别名 `cookie_key`。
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

    pub fn effective_cookie_name(&self) -> &str {
        self.cookie_name
            .as_deref()
            .unwrap_or(DEFAULT_STATELESS_COOKIE_NAME)
    }

    pub(crate) fn normalized_cookie_domain(&self) -> Option<String> {
        self.cookie_domain
            .as_deref()
            .map(|domain| domain.strip_prefix('.').unwrap_or(domain).to_owned())
    }

    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if !self.enabled {
            return Ok(());
        }
        if let Some(name) = &self.cookie_name {
            if !valid_cookie_name(name) {
                return Err(invalid("sso.cookie_name is not a valid cookie name"));
            }
        }
        if let Some(domain) = &self.cookie_domain {
            let normalized = domain.strip_prefix('.').unwrap_or(domain);
            if !valid_domain(normalized) {
                return Err(invalid("sso.cookie_domain is not a valid cookie domain"));
            }
        }
        if let Some(ns) = &self.session_namespace {
            if !valid_namespace(ns) {
                return Err(invalid(
                    "sso.session_namespace must be 1..=64 ASCII letters, digits, '_', '-', or '.'",
                ));
            }
        }
        if let Some(url) = &self.login_url {
            if !valid_login_url(url) {
                return Err(invalid(
                    "sso.login_url must be a local absolute path or http(s) URL without userinfo or fragment",
                ));
            }
        }
        for host in &self.allowed_redirect_hosts {
            if !valid_allowed_host(host) {
                return Err(invalid(
                    "sso.allowed_redirect_hosts entries must be valid hostnames or *.domain patterns",
                ));
            }
        }
        if let Some(key) = &self.shared_key {
            AppKey::from_base64(key.expose_secret()).map_err(|_| {
                invalid("sso.shared_key must be valid base64 encoding at least 32 bytes")
            })?;
        } else if self.stateless {
            return Err(invalid(
                "sso.stateless requires sso.shared_key (or sso.cookie_key) with at least 32 bytes base64",
            ));
        }
        if self.stateless_ttl_secs == Some(0) {
            return Err(invalid("sso.stateless_ttl_secs must be greater than 0"));
        }
        Ok(())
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
        validate_redirect_next(raw, &self.allowed_redirect_hosts, excluded_routes)
    }

    pub(crate) fn expand_next(&self, next: &str, headers: &HeaderMap) -> String {
        match self.login_url.as_deref() {
            Some(login_url) => expand_next_with_request_host(
                next,
                login_url,
                &self.allowed_redirect_hosts,
                headers,
            ),
            None => next.to_owned(),
        }
    }

    pub(crate) fn login_redirect_url(&self, next: Option<&str>) -> Option<String> {
        let login_url = self.login_url.as_deref()?;
        Some(build_sso_login_redirect(login_url, next))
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

/// 若启用了 Fly SSO 且既未开启无状态 Cookie 模式也未使用共享 Redis 会话，返回面向运维的切换提示。
pub(crate) fn diagnose_topology(
    sso: &FlySsoConfig,
    uses_shared_redis: bool,
    session_backend: SessionBackendKind,
) -> Option<&'static str> {
    if !sso.enabled
        || sso.stateless
        || uses_shared_redis
        || session_backend == SessionBackendKind::Redis
    {
        return None;
    }
    Some(
        "Fly SSO is enabled without stateless cookies or shared Redis sessions, which requires all apps to share the same SeaORM database; for independent business databases, enable FlySsoConfig::with_stateless(true).with_cookie_key(...) (or [fly.accounts.sso] stateless = true) or switch to shared Redis/Valkey via FlyDatabaseAccountPlugin::with_redis_sessions() / auth.backend = \"redis\"",
    )
}

fn invalid(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: FlyAccountConfig::NAMESPACE,
        message: message.to_owned(),
    }
}

fn valid_cookie_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COOKIE_NAME_BYTES
        && value
            .bytes()
            .all(|b| b > 0x20 && b < 0x7f && !b"()<>@,;:\\\"/[]?={}".contains(&b))
}

fn valid_domain(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_COOKIE_DOMAIN_BYTES
        && !value.starts_with('.')
        && !value.ends_with('.')
        && value.split('.').all(valid_domain_label)
}

fn valid_domain_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= 63
        && label
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && label
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphanumeric)
        && label
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

fn valid_namespace(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_NAMESPACE_BYTES
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn valid_login_url(value: &str) -> bool {
    if value.is_empty()
        || value.len() > MAX_LOGIN_URL_BYTES
        || value
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'\\' || b == b'#')
    {
        return false;
    }
    if value.starts_with('/') {
        return !value.starts_with("//");
    }
    if !(value.starts_with("http://") || value.starts_with("https://")) {
        return false;
    }
    let Ok(uri) = Uri::try_from(value) else {
        return false;
    };
    let Some(authority) = uri.authority() else {
        return false;
    };
    !authority.as_str().contains('@') && !authority.host().is_empty()
}

pub(super) fn valid_allowed_host(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_COOKIE_DOMAIN_BYTES
        || trimmed
            .bytes()
            .any(|b| b.is_ascii_control() || b == b' ' || b == b'/' || b == b'@' || b == b':')
    {
        return false;
    }
    if let Some(rest) = trimmed.strip_prefix("*.") {
        return valid_domain(rest);
    }
    valid_domain(trimmed)
}
