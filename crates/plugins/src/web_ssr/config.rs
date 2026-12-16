use crate::web_ssr::admission::DEFAULT_QUEUE_PER_SLOT;
use crate::web_ssr::csp::validate_csp_policy;
use crate::web_ssr::error::WebSsrError;
use axum::http::HeaderValue;
use kxed_core::{config_section, ConfigError, ConfigSection};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use tokio::sync::Semaphore;
use url::Url;

pub const DEFAULT_CONCURRENCY: usize = 4;
pub const DEFAULT_BUDGET_MS: u64 = 2_000;
pub const MAX_BUDGET_SECS: u64 = 60;
pub const DEFAULT_MEMORY_LIMIT_BYTES: usize = 64 * 1024 * 1024;
pub const DEFAULT_STACK_LIMIT_BYTES: usize = 512 * 1024;
pub const DEFAULT_DEBUG_STACK_LIMIT_BYTES: usize = 1536 * 1024;
pub const DEFAULT_MAX_SSR_CALLS: usize = 32;
pub const DEFAULT_GC_INTERVAL_REQUESTS: usize = 16;

/// `[web_ssr]` 配置段。
#[derive(Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
#[non_exhaustive]
pub struct WebSsrConfig {
    /// 构建产物根目录（包含 `web/` 与 `server/`）。
    pub dir: Option<PathBuf>,
    /// 站点对外公开源（例如 `https://app.example.com`）。
    pub origin: Option<String>,
    /// HTTP 挂载前缀（默认 `"/"`）。
    pub mount_path: String,
    /// 最大并发渲染请求数（默认 4）。
    pub max_concurrency: usize,
    /// 名额满时最多排队的请求数（缺省为 `max_concurrency` 的 4 倍，`0` 表示满额立即 503）；排队时间计入渲染预算。
    pub max_queued: Option<usize>,
    /// 单次渲染总预算（默认 `"2s"`）。
    pub render_timeout: String,
    /// Worker 线程池大小（`0` 表示自动 `min(num_cpus, 4)`）。
    pub pool_size: usize,
    /// 单个 QuickJS Runtime 内存上限（默认 64 MiB）。
    pub max_memory_bytes: usize,
    /// 单个 QuickJS Runtime 调用栈上限（默认 512 KiB）。
    pub max_stack_bytes: usize,
    /// 单次渲染最多允许调用 `__kxed_ssr_call` 次数（默认 32）。
    pub max_calls_per_render: usize,
    /// 开发期 Vite 客户端脚本路径或地址（例如 `"/@vite/client"`）。
    pub dev_vite_client: Option<String>,
    /// 是否自动将每次请求的 `csp_nonce` 注入 HTTP `Content-Security-Policy` 响应头（默认 `false`）。
    pub csp_nonce_header: bool,
    /// 启用 `csp_nonce_header` 时使用的基准 CSP 策略模板（支持 `{nonce}` 占位符；缺省时优先继承 `SecurityPlugin` 生效 CSP，否则回退 SSR 默认策略）。
    pub csp_policy: Option<String>,
    /// 匿名 SSR 页面（未登录、未写 Cookie 且页面未显式设置 `Cache-Control`）默认写入的 `Cache-Control` 响应头值。
    pub anonymous_cache_control: Option<String>,
}

impl Default for WebSsrConfig {
    fn default() -> Self {
        Self {
            dir: None,
            origin: None,
            mount_path: "/".to_owned(),
            max_concurrency: DEFAULT_CONCURRENCY,
            max_queued: None,
            render_timeout: "2s".to_owned(),
            pool_size: 0,
            max_memory_bytes: DEFAULT_MEMORY_LIMIT_BYTES,
            max_stack_bytes: DEFAULT_STACK_LIMIT_BYTES,
            max_calls_per_render: DEFAULT_MAX_SSR_CALLS,
            dev_vite_client: None,
            csp_nonce_header: false,
            csp_policy: None,
            anonymous_cache_control: None,
        }
    }
}

/// 由插件 builder 覆盖值与 `[web_ssr]` 配置合并后的运行时资源限额。
pub(crate) struct ResolvedLimits {
    pub(crate) pool_size: usize,
    pub(crate) max_concurrency: usize,
    pub(crate) max_queued: usize,
    pub(crate) budget: Duration,
    pub(crate) max_memory_bytes: usize,
    pub(crate) max_stack_bytes: usize,
    pub(crate) use_large_stack_thread: bool,
    pub(crate) max_calls: usize,
}

#[derive(Default)]
pub(crate) struct LimitOverrides {
    pub(crate) pool_size: Option<usize>,
    pub(crate) max_concurrency: Option<usize>,
    pub(crate) max_queued: Option<usize>,
    pub(crate) budget: Option<Duration>,
    pub(crate) max_memory_bytes: Option<usize>,
    pub(crate) max_stack_bytes: Option<usize>,
    pub(crate) max_calls_per_render: Option<usize>,
}

impl WebSsrConfig {
    #[must_use]
    pub fn with_anonymous_cache_control(mut self, value: impl Into<String>) -> Self {
        self.anonymous_cache_control = Some(value.into());
        self
    }

    pub fn render_budget(&self) -> Result<Duration, ConfigError> {
        parse_duration(&self.render_timeout).map_err(|msg| ConfigError::Section {
            namespace: Self::NAMESPACE,
            message: msg,
        })
    }

    pub(crate) fn resolve_limits(&self, overrides: &LimitOverrides) -> ResolvedLimits {
        let pool_size = overrides.pool_size.unwrap_or_else(|| {
            if self.pool_size > 0 {
                self.pool_size
            } else {
                default_pool_size()
            }
        });
        let max_concurrency = overrides
            .max_concurrency
            .unwrap_or(self.max_concurrency.max(DEFAULT_CONCURRENCY.min(1)));
        let max_queued = overrides
            .max_queued
            .or(self.max_queued)
            .unwrap_or(max_concurrency.saturating_mul(DEFAULT_QUEUE_PER_SLOT))
            .min(Semaphore::MAX_PERMITS);
        let budget = overrides.budget.unwrap_or_else(|| {
            let d = self
                .render_budget()
                .unwrap_or_else(|_| Duration::from_millis(DEFAULT_BUDGET_MS));
            if d.is_zero() {
                Duration::from_millis(DEFAULT_BUDGET_MS)
            } else {
                d
            }
        });
        let default_stack = if cfg!(debug_assertions) {
            DEFAULT_DEBUG_STACK_LIMIT_BYTES
        } else {
            DEFAULT_STACK_LIMIT_BYTES
        };
        let max_stack_bytes = overrides
            .max_stack_bytes
            .unwrap_or_else(|| self.max_stack_bytes.max(default_stack));
        let use_large_stack_thread = cfg!(debug_assertions) || max_stack_bytes > 1024 * 1024;
        ResolvedLimits {
            pool_size,
            max_concurrency,
            max_queued,
            budget,
            max_memory_bytes: overrides
                .max_memory_bytes
                .unwrap_or(self.max_memory_bytes.max(DEFAULT_MEMORY_LIMIT_BYTES)),
            max_stack_bytes,
            use_large_stack_thread,
            max_calls: overrides
                .max_calls_per_render
                .unwrap_or(self.max_calls_per_render.max(DEFAULT_MAX_SSR_CALLS.min(1))),
        }
    }

    pub(crate) fn effective_dev_vite_client(
        &self,
        dev_vite_enabled: bool,
        override_client: Option<&str>,
    ) -> Option<String> {
        if dev_vite_enabled {
            override_client
                .map(str::to_owned)
                .or_else(|| self.dev_vite_client.clone())
                .or_else(|| Some("/@vite/client".to_owned()))
        } else {
            self.dev_vite_client.clone()
        }
    }
}

config_section!(WebSsrConfig, owners = [crate::web_ssr::WebSsrPlugin]);

impl ConfigSection for WebSsrConfig {
    const NAMESPACE: &'static str = "web_ssr";

    fn defaults() -> Value {
        json!({
            "mount_path": "/",
            "max_concurrency": DEFAULT_CONCURRENCY,
            "render_timeout": "2s",
            "pool_size": 0,
            "max_memory_bytes": DEFAULT_MEMORY_LIMIT_BYTES,
            "max_stack_bytes": DEFAULT_STACK_LIMIT_BYTES,
            "max_calls_per_render": DEFAULT_MAX_SSR_CALLS,
            "csp_nonce_header": false,
        })
    }

    fn validate(&self) -> Result<(), ConfigError> {
        if self.max_concurrency == 0 || self.max_concurrency > tokio::sync::Semaphore::MAX_PERMITS {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_concurrency must be between 1 and Semaphore::MAX_PERMITS".to_owned(),
            });
        }
        if self
            .max_queued
            .is_some_and(|queued| queued > tokio::sync::Semaphore::MAX_PERMITS)
        {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_queued must not exceed Semaphore::MAX_PERMITS".to_owned(),
            });
        }
        let budget = self.render_budget()?;
        if budget.is_zero() || budget > Duration::from_secs(MAX_BUDGET_SECS) {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "render_timeout must be > 0s and <= 60s".to_owned(),
            });
        }
        if self.max_memory_bytes < 1024 * 1024 {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_memory_bytes must be at least 1 MiB".to_owned(),
            });
        }
        if self.max_stack_bytes < 64 * 1024 {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_stack_bytes must be at least 64 KiB".to_owned(),
            });
        }
        if self.max_calls_per_render == 0 {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "max_calls_per_render must be at least 1".to_owned(),
            });
        }
        if let Some(origin) = &self.origin {
            validate_origin(origin).map_err(|err| ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: err.to_string(),
            })?;
        }
        if let Some(policy) = &self.csp_policy {
            validate_csp_policy(policy).map_err(|message| ConfigError::Section {
                namespace: Self::NAMESPACE,
                message,
            })?;
        }
        if let Some(cache_control) = &self.anonymous_cache_control {
            parse_anonymous_cache_control(cache_control).map_err(|message| {
                ConfigError::Section {
                    namespace: Self::NAMESPACE,
                    message,
                }
            })?;
        }
        Ok(())
    }
}

pub(crate) fn parse_anonymous_cache_control(raw: &str) -> Result<HeaderValue, String> {
    if raw.contains(['\r', '\n', '\0']) {
        return Err("anonymous_cache_control must not contain CR, LF or NUL characters".to_owned());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("anonymous_cache_control must not be empty".to_owned());
    }
    let value = HeaderValue::from_str(trimmed)
        .map_err(|err| format!("invalid anonymous_cache_control header value: {err}"))?;
    value
        .to_str()
        .map_err(|err| format!("invalid anonymous_cache_control header value: {err}"))?;
    Ok(value)
}

fn parse_duration(raw: &str) -> Result<Duration, String> {
    let trimmed = raw.trim();
    if let Some(ms) = trimmed.strip_suffix("ms") {
        let val: u64 = ms
            .trim()
            .parse()
            .map_err(|_| format!("invalid render_timeout {raw:?}"))?;
        return Ok(Duration::from_millis(val));
    }
    if let Some(s) = trimmed.strip_suffix('s') {
        let val: u64 = s
            .trim()
            .parse()
            .map_err(|_| format!("invalid render_timeout {raw:?}"))?;
        return Ok(Duration::from_secs(val));
    }
    Err(format!(
        "invalid render_timeout {raw:?}; use ms or s suffix (e.g. \"2s\", \"500ms\")"
    ))
}

/// 解析默认工作线程数：`min(available_parallelism, 4)`。
pub fn default_pool_size() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 4))
        .unwrap_or(1)
}

/// 校验 HTTP(S) 站点源（不含路径、查询串、片段与凭据）。
pub fn validate_origin(origin: &str) -> Result<Url, WebSsrError> {
    let base = Url::parse(origin).map_err(|err| WebSsrError::InvalidOrigin(err.to_string()))?;
    if !matches!(base.scheme(), "http" | "https")
        || !base.username().is_empty()
        || base.password().is_some()
        || base.path() != "/"
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(WebSsrError::InvalidOrigin(
            "expected HTTP(S) origin without path, query, fragment or credentials".to_owned(),
        ));
    }
    Ok(base)
}

/// 校验并规范化不经 SSR 渲染的路由前缀列表。
pub fn normalize_unrendered_routes<I>(routes: I) -> Result<Vec<String>, WebSsrError>
where
    I: IntoIterator,
    I::Item: Into<String>,
{
    routes
        .into_iter()
        .map(Into::into)
        .map(|route| {
            let trimmed = route.trim_end_matches('/');
            let valid = route.starts_with('/')
                && !trimmed.is_empty()
                && !route.contains(['?', '#', '*', '\\'])
                && !route.split('/').any(|seg| seg == "." || seg == "..");
            valid
                .then(|| trimmed.to_owned())
                .ok_or_else(|| WebSsrError::InvalidRoute(format!("invalid route: {route}")))
        })
        .collect()
}
