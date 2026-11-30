use axum::http::header::{HeaderName, ACCEPT_ENCODING, ACCEPT_LANGUAGE};
use axum::http::StatusCode;
use std::collections::BTreeSet;
use std::time::Duration;

/// 默认整页缓存有效期。
pub const DEFAULT_RESPONSE_CACHE_TTL: Duration = Duration::from_secs(60);

/// 默认允许入缓存的最大响应体字节数（2 MiB）。
pub const DEFAULT_MAX_BODY_BYTES: usize = 2 * 1024 * 1024;

/// 未在白名单与忽略列表中声明的查询参数处理策略。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResponseCacheQueryMode {
    /// 遇到未声明查询参数时直接绕过缓存，默认策略，防止缓存键爆炸与缓存投毒。
    #[default]
    BypassOnUnknown,
    /// 忽略未声明查询参数，不纳入缓存键。
    IgnoreUnknown,
}

/// 防投毒匿名整页 HTTP 响应缓存中间件配置。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct ResponseCacheConfig {
    pub(crate) namespace: String,
    pub(crate) ttl: Duration,
    pub(crate) max_body_bytes: usize,
    pub(crate) allowed_statuses: Vec<StatusCode>,
    pub(crate) allowed_query_params: BTreeSet<String>,
    pub(crate) ignored_query_params: BTreeSet<String>,
    pub(crate) query_mode: ResponseCacheQueryMode,
    pub(crate) ignored_cookies: BTreeSet<String>,
    pub(crate) vary_headers: Vec<HeaderName>,
    pub(crate) tags: Vec<String>,
    pub(crate) stale_if_error: Option<Duration>,
    pub(crate) status_header: bool,
}

impl Default for ResponseCacheConfig {
    fn default() -> Self {
        Self::new(DEFAULT_RESPONSE_CACHE_TTL)
    }
}

impl ResponseCacheConfig {
    /// 使用安全默认值创建配置：仅缓存 `200 OK`、2 MiB 上限、未知查询参数绕过、`Vary` 含 `Accept-Language` 与 `Accept-Encoding`。
    pub fn new(ttl: Duration) -> Self {
        Self {
            namespace: String::from("http"),
            ttl,
            max_body_bytes: DEFAULT_MAX_BODY_BYTES,
            allowed_statuses: vec![StatusCode::OK],
            allowed_query_params: BTreeSet::new(),
            ignored_query_params: BTreeSet::new(),
            query_mode: ResponseCacheQueryMode::BypassOnUnknown,
            ignored_cookies: BTreeSet::new(),
            vary_headers: vec![ACCEPT_LANGUAGE, ACCEPT_ENCODING],
            tags: Vec::new(),
            stale_if_error: None,
            status_header: true,
        }
    }

    /// 设置缓存有效期。
    pub fn ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl;
        self
    }

    /// 设置缓存命名空间，用于隔离不同站点或路由组的代次键与缓存键。
    pub fn namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    /// 设置允许写入缓存的最大响应体字节数，超限响应不入缓存并直接透传。
    pub fn max_body_bytes(mut self, bytes: usize) -> Self {
        self.max_body_bytes = bytes;
        self
    }

    /// 设置允许缓存的 HTTP 状态码列表，默认仅 `[200 OK]`。
    pub fn allow_statuses<I>(mut self, statuses: I) -> Self
    where
        I: IntoIterator<Item = StatusCode>,
    {
        self.allowed_statuses = statuses.into_iter().collect();
        self
    }

    /// 声明参与缓存键计算的查询参数白名单。
    pub fn allow_query_params<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for name in names {
            let key = name.as_ref().trim();
            if !key.is_empty() {
                self.allowed_query_params.insert(key.to_owned());
            }
        }
        self
    }

    /// 声明可安全忽略的追踪类查询参数（如 `utm_source`），既不参与缓存键也不触发未知参数绕过。
    pub fn ignore_query_params<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for name in names {
            let key = name.as_ref().trim();
            if !key.is_empty() {
                self.ignored_query_params.insert(key.to_owned());
            }
        }
        self
    }

    /// 设置未声明查询参数的处理策略。
    pub fn query_mode(mut self, mode: ResponseCacheQueryMode) -> Self {
        self.query_mode = mode;
        self
    }

    /// 声明不影响匿名页面内容的 Cookie 名称白名单（如语言或主题 Cookie），请求仅含白名单 Cookie 时允许命中缓存。
    pub fn ignore_cookies<I, S>(mut self, names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for name in names {
            let key = name.as_ref().trim();
            if !key.is_empty() {
                self.ignored_cookies.insert(key.to_owned());
            }
        }
        self
    }

    /// 替换参与缓存键计算的请求头白名单，默认包含 `Accept-Language` 与 `Accept-Encoding`。
    pub fn vary_headers<I>(mut self, headers: I) -> Self
    where
        I: IntoIterator<Item = HeaderName>,
    {
        self.vary_headers = headers.into_iter().collect();
        self
    }

    /// 绑定按标签失效的标签列表，可通过 [`ResponseCache::invalidate_tag`](crate::cache::ResponseCache::invalidate_tag) 整批失效。
    pub fn tags<I, S>(mut self, tags: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut list: Vec<String> = tags.into_iter().map(Into::into).collect();
        list.sort_unstable();
        list.dedup();
        self.tags = list;
        self
    }

    /// 上游返回 5xx 时允许在过期后继续使用陈旧缓存的宽限窗口。
    pub fn stale_if_error(mut self, window: Duration) -> Self {
        self.stale_if_error = (!window.is_zero()).then_some(window);
        self
    }

    /// 关闭响应里的 `X-Cache` 状态头输出。
    pub fn without_status_header(mut self) -> Self {
        self.status_header = false;
        self
    }
}
