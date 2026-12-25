use kxed_core::AppErr;
use kxed_core::http::extract::{FromRequestParts, OptionalFromRequestParts};
use kxed_core::http::request::Parts;
use std::convert::Infallible;
use std::fmt;

/// 经 `IdempotencyLayer` 校验通过后写入 Axum `Request::extensions()` 的幂等上下文。
/// 下游 handler 可直接提取 `IdempotencyKey`、`Option<IdempotencyKey>` 或 `Extension<IdempotencyKey>`，无需业务中间件改写 JSON 请求体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdempotencyKey {
    raw: String,
    scoped: String,
    operation_id: String,
}

impl IdempotencyKey {
    pub(crate) fn new(raw: String, scoped: String, operation_id: String) -> Self {
        Self {
            raw,
            scoped,
            operation_id,
        }
    }

    /// 客户端请求头 `Idempotency-Key` 的原始值。
    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// [`Self::raw`] 的便捷别名。
    pub fn as_str(&self) -> &str {
        &self.raw
    }

    /// 按调用方 primary guard 身份隔离后的作用域键（同 `IdempotencyKeyHeader::as_str()`）。
    pub fn scoped(&self) -> &str {
        &self.scoped
    }

    /// 本次幂等执行对应的 64 位时间有序操作编号。
    pub fn operation_id(&self) -> &str {
        &self.operation_id
    }
}

impl fmt::Display for IdempotencyKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.raw)
    }
}

impl<S: Send + Sync> FromRequestParts<S> for IdempotencyKey {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        parts.extensions.get::<Self>().cloned().ok_or_else(|| {
            AppErr::bad_request("idempotency-key header is required")
                .with_code("cache_idempotency_key_required")
        })
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for IdempotencyKey {
    type Rejection = Infallible;

    async fn from_request_parts(
        parts: &mut Parts,
        _state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        Ok(parts.extensions.get::<Self>().cloned())
    }
}
