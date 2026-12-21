//! JSON-RPC 2.0 严格单请求选项与可配置协议错误格式化器。

use super::types::{JsonRpcError, JsonRpcId};
use axum::http::HeaderMap;
use axum::response::Response;

/// 严格单请求模式下字符串 `id` 的默认最大字节数。
pub const DEFAULT_STRICT_MAX_ID_BYTES: usize = 128;

/// JSON-RPC 2.0 严格单请求模式选项：按需启用，兼容默认宽松行为。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonRpcStrictSingleOptions {
    require_non_empty_string_id: bool,
    max_id_bytes: Option<usize>,
    reject_unknown_fields: bool,
    reject_duplicate_fields: bool,
    require_params_field: bool,
    auth_before_parse: bool,
}

impl Default for JsonRpcStrictSingleOptions {
    fn default() -> Self {
        Self::new()
    }
}

impl JsonRpcStrictSingleOptions {
    /// 构造默认严格单请求选项：要求非空字符串 `id`（默认上限 128 字节）、拒绝未知字段与重复字段，鉴权顺序与 `params` 可选性默认不变。
    pub fn new() -> Self {
        Self {
            require_non_empty_string_id: true,
            max_id_bytes: Some(DEFAULT_STRICT_MAX_ID_BYTES),
            reject_unknown_fields: true,
            reject_duplicate_fields: true,
            require_params_field: false,
            auth_before_parse: false,
        }
    }

    /// 开关是否要求 `id` 为非空且非纯空白的字符串（默认 `true`）。
    #[must_use]
    pub fn with_require_non_empty_string_id(mut self, required: bool) -> Self {
        self.require_non_empty_string_id = required;
        self
    }

    value_builders! {
        /// 设置字符串 `id` 的最大字节上限（默认 `Some(128)`；`None` 表示不限，设为 `Some(0)` 会在配置校验失败）。
        #[must_use]
        with_max_id_bytes(limit: Option<usize>) => max_id_bytes = limit;
        /// 开关是否拒绝顶层未知字段（仅允许 `jsonrpc`/`method`/`params`/`id`，默认 `true`）。
        #[must_use]
        with_reject_unknown_fields(reject: bool) => reject_unknown_fields = reject;
        /// 开关是否拒绝 JSON 对象中的重复字段（顶层与嵌套对象均生效，默认 `true`）。
        #[must_use]
        with_reject_duplicate_fields(reject: bool) => reject_duplicate_fields = reject;
        /// 开关是否强制要求请求对象显式包含 `params` 字段（默认 `false`；开启后省略 `params` 返回 `-32600`，显式 `null`/对象/数组仍允许通过）。
        #[must_use]
        with_require_params_field(required: bool) => require_params_field = required;
        /// 开关是否在读取和解析请求体 JSON 之前先执行鉴权（默认 `false`）。
        #[must_use]
        with_auth_before_parse(enabled: bool) => auth_before_parse = enabled;
    }

    pub fn is_non_empty_string_id_required(&self) -> bool {
        self.require_non_empty_string_id
    }

    pub fn max_id_bytes(&self) -> Option<usize> {
        self.max_id_bytes
    }

    pub fn should_reject_unknown_fields(&self) -> bool {
        self.reject_unknown_fields
    }

    pub fn should_reject_duplicate_fields(&self) -> bool {
        self.reject_duplicate_fields
    }

    pub fn is_params_field_required(&self) -> bool {
        self.require_params_field
    }

    pub fn is_auth_before_parse(&self) -> bool {
        self.auth_before_parse
    }
}

/// JSON-RPC 服务端协议错误分类，供自定义协议错误格式化器按需映射状态码或错误体。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonRpcProtocolErrorKind {
    /// 请求体超过 `max_body_bytes` 上限。
    BodyTooLarge,
    /// 读取 HTTP 请求体失败。
    BodyUnreadable,
    /// 请求体不是合法 JSON（`-32700`）。
    ParseError,
    /// 请求违反 JSON-RPC 2.0 协议或严格单请求约束（`-32600`）。
    InvalidRequest,
    /// 参数结构不符合端点约束（`-32602`）。
    InvalidParams,
    /// 服务端请求上下文缺失等内部错误（`-32603`）。
    InternalError,
}

/// 传递给 [`JsonRpcProtocolErrorFormatter`] 的协议错误上下文。
#[derive(Clone, Debug)]
pub struct JsonRpcProtocolErrorCtx<'a> {
    pub kind: JsonRpcProtocolErrorKind,
    pub id: JsonRpcId,
    pub error: JsonRpcError,
    pub headers: &'a HeaderMap,
}

/// 自定义 JSON-RPC 协议错误响应格式（可覆盖 HTTP 状态码、错误体结构或附加 `error.data`）。
pub trait JsonRpcProtocolErrorFormatter: Send + Sync {
    fn format(&self, ctx: JsonRpcProtocolErrorCtx<'_>) -> Response;
}

impl<F> JsonRpcProtocolErrorFormatter for F
where
    F: Fn(JsonRpcProtocolErrorCtx<'_>) -> Response + Send + Sync,
{
    fn format(&self, ctx: JsonRpcProtocolErrorCtx<'_>) -> Response {
        self(ctx)
    }
}
