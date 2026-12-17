//! 为 kxed 提供出站 HTTP 客户端：`http_client.*` 配置期限与 User-Agent，失败按 `CallFailure` 分类，重试只在可重发的结局上进行，期限受 `AppCtx::deadline()` 剩余时间约束。`testing` feature 带 `HttpFake`。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::http_client::AppCtxHttp;
//! use serde::Deserialize;
//! use std::time::Duration;
//!
//! #[derive(Deserialize)]
//! struct Rate {
//!     usd: f64,
//! }
//!
//! async fn rate(ctx: AppCtx) -> Result<String, AppErr> {
//!     let rate: Rate = ctx
//!         .http()?
//!         .get("https://api.example.com/rate")
//!         .timeout(Duration::from_secs(3))
//!         .retry(3, Duration::from_millis(200))
//!         .receive_json()
//!         .await?;
//!     Ok(rate.usd.to_string())
//! }
//! ```

mod client;
mod config;
mod ctx;
mod error;
#[cfg(feature = "testing")]
mod fake;
mod pacer;
mod plugin;
mod trace;

pub use client::{
    parse_retry_after, HttpClient, HttpRequest, HttpResponse, MultipartForm, MultipartPart,
    ProtocolRetryPolicy, RedirectPolicy, MAX_RESPONSE_BYTES,
};
pub use config::HttpClientConfig;
pub use ctx::AppCtxHttp;
pub use error::HttpClientError;
#[cfg(feature = "testing")]
#[cfg_attr(docsrs, doc(cfg(feature = "testing")))]
pub use fake::{FakeResponse, HttpFake, RecordedRequest};
pub use pacer::{
    AimdConfig, CircuitBreakerConfig, CircuitPermit, CircuitState, OutboundPacer, PacerConstraint,
    PacerDecision, PacerPriority, TargetCircuitBreaker,
};
pub use plugin::{HttpClientCapability, HttpClientPlugin};
pub use reqwest::Method;

#[cfg(doctest)]
mod readme_examples {}
