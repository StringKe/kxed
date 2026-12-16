use axum::http::request::Parts;
use axum::http::{Method, Request};
use axum::response::Response;
use bytes::Bytes;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

/// 已完成响应的默认幂等保留期（24 小时）。
pub const DEFAULT_IDEMPOTENCY_TTL: Duration = Duration::from_secs(24 * 60 * 60);

/// 执行中占坑标记的默认超时（60 秒），进程崩溃时到期自动解锁。
pub const DEFAULT_IN_FLIGHT_TTL: Duration = Duration::from_secs(60);

/// 幂等指纹计算允许缓冲的默认最大请求体字节数（1 MiB）。
pub const DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES: usize = 1024 * 1024;

/// 允许缓存重放的默认最大响应体字节数（1 MiB）。
pub const DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES: usize = 1024 * 1024;

/// 单次请求头 `Idempotency-Key` 允许的最大字节数。
pub(crate) const MAX_CLIENT_KEY_BYTES: usize = 256;

/// 自定义业务指纹计算器：接收方法、URI、请求头、扩展与已缓冲请求体字节，返回稳定指纹文本。
pub type IdempotencyFingerprinter = Arc<dyn Fn(&Request<Bytes>) -> String + Send + Sync>;

/// 自定义幂等键作用域提取器：接收请求元信息（方法、URI、请求头与扩展），返回隔离作用域文本；
/// 返回 `None` 时回退默认 `RequestContext` 身份作用域。
pub type IdempotencyKeyScopeExtractor = Arc<dyn Fn(&Parts) -> Option<String> + Send + Sync>;

/// 幂等冲突类别（供自定义冲突响应 formatter 渲染协议信封）。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IdempotencyConflict {
    /// 相同幂等键与指纹的请求仍在处理中。
    InFlight {
        raw_key: String,
        operation_id: Option<String>,
    },
    /// 相同幂等键已被不同请求指纹占用。
    PayloadMismatch { raw_key: String },
}

impl IdempotencyConflict {
    /// 生成框架默认 409 冲突响应（含 `Retry-After` 与 `idempotency-operation-id` 头）。
    pub fn default_response(&self) -> Response {
        match self {
            Self::InFlight { operation_id, .. } => {
                super::outcome::default_conflict_in_flight(operation_id.as_deref())
            }
            Self::PayloadMismatch { .. } => super::outcome::default_conflict_mismatch(),
        }
    }
}

/// 自定义幂等冲突响应渲染器。
pub type IdempotencyConflictFormatter = Arc<dyn Fn(&IdempotencyConflict) -> Response + Send + Sync>;

/// HTTP 路由级幂等中间件配置。
#[derive(Clone)]
pub struct IdempotencyConfig {
    pub(crate) namespace: String,
    pub(crate) ttl: Duration,
    pub(crate) in_flight_ttl: Duration,
    pub(crate) require_key: bool,
    pub(crate) max_request_bytes: usize,
    pub(crate) max_response_bytes: usize,
    pub(crate) cache_5xx: bool,
    pub(crate) fail_open: bool,
    pub(crate) replay_header: bool,
    pub(crate) methods: Vec<Method>,
    pub(crate) fingerprinter: Option<IdempotencyFingerprinter>,
    pub(crate) key_scope_extractor: Option<IdempotencyKeyScopeExtractor>,
    pub(crate) conflict_formatter: Option<IdempotencyConflictFormatter>,
}

impl fmt::Debug for IdempotencyConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("IdempotencyConfig")
            .field("namespace", &self.namespace)
            .field("ttl", &self.ttl)
            .field("in_flight_ttl", &self.in_flight_ttl)
            .field("require_key", &self.require_key)
            .field("max_request_bytes", &self.max_request_bytes)
            .field("max_response_bytes", &self.max_response_bytes)
            .field("cache_5xx", &self.cache_5xx)
            .field("fail_open", &self.fail_open)
            .field("replay_header", &self.replay_header)
            .field("methods", &self.methods)
            .field("custom_fingerprinter", &self.fingerprinter.is_some())
            .field("custom_key_scope", &self.key_scope_extractor.is_some())
            .field(
                "custom_conflict_formatter",
                &self.conflict_formatter.is_some(),
            )
            .finish()
    }
}

impl Default for IdempotencyConfig {
    fn default() -> Self {
        Self::new()
    }
}

impl IdempotencyConfig {
    /// 构造默认幂等配置：保护 `POST/PUT/PATCH/DELETE`、24h 保留期、60s 占坑期、默认 fail-closed（存储故障回 503）。
    pub fn new() -> Self {
        Self {
            namespace: "default".to_owned(),
            ttl: DEFAULT_IDEMPOTENCY_TTL,
            in_flight_ttl: DEFAULT_IN_FLIGHT_TTL,
            require_key: false,
            max_request_bytes: DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES,
            max_response_bytes: DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES,
            cache_5xx: false,
            fail_open: false,
            replay_header: true,
            methods: vec![Method::POST, Method::PUT, Method::PATCH, Method::DELETE],
            fingerprinter: None,
            key_scope_extractor: None,
            conflict_formatter: None,
        }
    }

    /// 区分不同业务域或路由组的缓存命名空间。
    pub fn with_namespace(mut self, namespace: impl Into<String>) -> Self {
        self.namespace = namespace.into();
        self
    }

    /// 设置已完成响应的幂等重放保留期。
    pub fn with_ttl(mut self, ttl: Duration) -> Self {
        self.ttl = ttl.max(Duration::from_secs(1));
        self
    }

    /// 设置处理中占坑标记的过期时间。
    pub fn with_in_flight_ttl(mut self, ttl: Duration) -> Self {
        self.in_flight_ttl = ttl.max(Duration::from_secs(1));
        self
    }

    /// 是否强制要求客户端携带 `Idempotency-Key` 头；为 `true` 时缺失返回 400 `cache_idempotency_key_required`。
    pub fn with_require_key(mut self, required: bool) -> Self {
        self.require_key = required;
        self
    }

    /// 限制指纹计算缓冲的最大请求体字节数，超限返回 413。
    pub fn with_max_request_bytes(mut self, bytes: usize) -> Self {
        self.max_request_bytes = bytes;
        self
    }

    /// 限制允许缓存重放的最大响应体字节数，超限不缓存并释放占坑。
    pub fn with_max_response_bytes(mut self, bytes: usize) -> Self {
        self.max_response_bytes = bytes;
        self
    }

    /// 是否缓存 5xx 响应；默认 `false`（释放占坑允许同键重试）。
    pub fn with_cache_5xx(mut self, enabled: bool) -> Self {
        self.cache_5xx = enabled;
        self
    }

    /// 存储不可用时是否降级放行；默认 `false`（fail-closed 返回 503，避免写操作双花）。
    pub fn with_fail_open(mut self, fail_open: bool) -> Self {
        self.fail_open = fail_open;
        self
    }

    /// 是否在响应中附加 `Idempotency-Replayed: true|false` 头（默认开启）。
    pub fn with_replay_header(mut self, enabled: bool) -> Self {
        self.replay_header = enabled;
        self
    }

    /// 自定义需要幂等保护的 HTTP 方法集合。
    pub fn with_methods<I: IntoIterator<Item = Method>>(mut self, methods: I) -> Self {
        self.methods = methods.into_iter().collect();
        self
    }

    /// 配置自定义业务指纹计算器；指纹不一致时返回 409 `idempotency_conflict`。
    pub fn with_fingerprinter<F>(mut self, fingerprinter: F) -> Self
    where
        F: Fn(&Request<Bytes>) -> String + Send + Sync + 'static,
    {
        self.fingerprinter = Some(Arc::new(fingerprinter));
        self
    }

    /// 配置自定义幂等键作用域提取器（无需把业务隔离维度伪装写入 `RequestContext::identity`）。
    pub fn with_key_scope_extractor<F>(mut self, extractor: F) -> Self
    where
        F: Fn(&Parts) -> Option<String> + Send + Sync + 'static,
    {
        self.key_scope_extractor = Some(Arc::new(extractor));
        self
    }

    /// 配置自定义冲突响应 formatter（覆盖默认 409 JSON 响应，支持输出业务协议信封）。
    pub fn with_conflict_formatter<F>(mut self, formatter: F) -> Self
    where
        F: Fn(&IdempotencyConflict) -> Response + Send + Sync + 'static,
    {
        self.conflict_formatter = Some(Arc::new(formatter));
        self
    }

    pub(crate) fn applies_to(&self, method: &Method) -> bool {
        self.methods.iter().any(|candidate| candidate == method)
    }
}
