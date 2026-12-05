//! 声明式 HTTP 路由级幂等中间件：基于 `Cache`（Memory / Redis / Valkey / SQL）的单键 CAS 状态机，提供并发 409 冲突检测、载荷指纹校验与完整响应重放。

mod config;
mod service;
mod store;

#[cfg(test)]
mod tests;

pub use config::{
    IdempotencyConfig, DEFAULT_IDEMPOTENCY_TTL, DEFAULT_IN_FLIGHT_TTL,
    DEFAULT_MAX_IDEMPOTENCY_REQUEST_BYTES, DEFAULT_MAX_IDEMPOTENCY_RESPONSE_BYTES,
};
pub use service::{IdempotencyLayer, IdempotencyService};

use crate::cache::Cache;

/// 构造声明式 HTTP 路由级幂等 Tower 层，可直接挂到 `Router::layer` 或 `RouteGroup::layer`。
pub fn idempotency(cache: Cache, config: IdempotencyConfig) -> IdempotencyLayer {
    IdempotencyLayer::new(cache, config)
}
