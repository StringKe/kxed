//! 阶段 2 的 `/_rpc` 集成用例。测试用的 procedure 在 `main.rs` 登记，覆盖 query、mutation、流、`public`、`UploadRef` 与 `int64` 字段。

mod config;
mod consistency;
mod describe;
mod http;
mod lifecycle;
mod log_capture;
mod logs;
#[cfg(feature = "procedure-client")]
mod remote;
mod rest;
mod rest_support;
mod streams;
mod support;
mod uploads;

use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{mutation, query, subscription, Streamed, UploadRef};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Echo {
    #[garde(length(chars, min = 1, max = 32))]
    pub text: String,
}

#[query(name = "test.whoami")]
async fn whoami(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[query(name = "test.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[mutation(name = "test.echo")]
async fn echo(_ctx: &AppCtx, input: Echo) -> Result<String, AppErr> {
    Ok(input.text)
}

#[mutation(name = "test.internal", internal)]
async fn internal_only(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("internal".to_owned())
}

#[derive(Debug, Clone, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Tick {
    pub n: u64,
}

#[subscription(name = "test.ticks")]
async fn ticks(_ctx: &AppCtx) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter(
        (0..3).map(|n| Ok(Tick { n })),
    )))
}

/// 只给断线用例调用：每次调用推进一次计数，用例据它证明断线不重调。
static DROPPED_CALLS: AtomicU64 = AtomicU64::new(0);

#[subscription(name = "test.dropped")]
async fn dropped(_ctx: &AppCtx) -> Result<Streamed<Tick>, AppErr> {
    DROPPED_CALLS.fetch_add(1, Ordering::SeqCst);
    Ok(Streamed::new(futures_util::stream::iter(
        (0..3).map(|n| Ok(Tick { n })),
    )))
}

#[subscription(name = "test.forever")]
async fn forever(_ctx: &AppCtx) -> Result<Streamed<Tick>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

pub(crate) fn dropped_calls() -> u64 {
    DROPPED_CALLS.load(Ordering::SeqCst)
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Attach {
    #[garde(skip)]
    pub file: UploadRef,
}

#[mutation(name = "test.attach")]
async fn attach(_ctx: &AppCtx, input: Attach) -> Result<String, AppErr> {
    Ok(input.file.token().to_owned())
}

/// 只有 output 带无上界的 u64：JS 客户端读响应里的 id 一样丢精度。
#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Receipt {
    pub id: u64,
}

#[query(name = "test.receipt")]
async fn receipt(_ctx: &AppCtx) -> Result<Receipt, AppErr> {
    Ok(Receipt { id: 1 })
}

#[query(name = "test.audit", permission = "audit.read")]
async fn audit(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("audit".to_owned())
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Fetch {
    #[garde(skip)]
    pub id: u64,
}

#[mutation(name = "test.fetch")]
async fn fetch(_ctx: &AppCtx, input: Fetch) -> Result<u64, AppErr> {
    Ok(input.id)
}
