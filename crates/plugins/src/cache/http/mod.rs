//! 防投毒匿名整页 HTTP 响应缓存中间件：单飞防击穿、ETag 304 协商、按代/按标签失效与有态请求自动绕过。

mod config;
mod controller;
mod policy;
mod service;
mod singleflight;
mod store;

#[cfg(test)]
mod tests;

pub use config::{
    ResponseCacheConfig, ResponseCacheQueryMode, DEFAULT_MAX_BODY_BYTES, DEFAULT_RESPONSE_CACHE_TTL,
};
pub use controller::ResponseCache;
pub use service::{ResponseCacheLayer, ResponseCacheService};

use crate::cache::Cache;

/// 构造防投毒匿名整页 HTTP 响应缓存 Tower 层，可直接挂到 `Router::layer` 或 `RouteGroup::layer`。
pub fn response_cache(cache: Cache, config: ResponseCacheConfig) -> ResponseCacheLayer {
    ResponseCacheLayer::new(cache, config)
}
