//! `Desktop` 的端到端用例：同一个测试 binary 既当远程 kxed，又当嵌入的本机 kxed，放置表决定每个名字在哪执行。
//! `test.local.` 前缀的 procedure 在混合模式下留在本机，其余转发远程。

mod cancel;
mod embedded;
mod entries;
mod guarded;
mod modes;
mod network;
mod ota;
mod pages;
mod periodic;
mod recheck;
mod revocation;
mod streams;
mod support;
mod window;

use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{mutation, query, subscription, Streamed};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Login {
    #[garde(length(chars, min = 1, max = 32))]
    pub subject: String,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Signed {
    pub token: String,
    pub subject: String,
}

/// 远程的登录：测试里 token 就是 subject，远程的 Bearer 层把它还原成身份。
#[mutation(name = "test.login", public)]
async fn login(_ctx: &AppCtx, input: Login) -> Result<Signed, AppErr> {
    Ok(Signed {
        token: input.subject.clone(),
        subject: input.subject,
    })
}

static LOGOUTS: AtomicU64 = AtomicU64::new(0);

#[mutation(name = "test.logout")]
async fn logout(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.require_identity().await?;
    LOGOUTS.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

pub(crate) fn logouts() -> u64 {
    LOGOUTS.load(Ordering::SeqCst)
}

#[query(name = "test.whoami")]
async fn whoami(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[query(name = "test.local.whoami")]
async fn local_whoami(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[query(name = "test.local.ping", public)]
async fn ping(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("pong".to_owned())
}

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Note {
    #[garde(length(chars, min = 1, max = 32))]
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Noted {
    pub text: String,
    pub subject: String,
    pub tenant: Option<String>,
}

/// 页面在 input 里夹带的 subject、tenant 不是 input 字段，身份只来自本进程保管的凭据。
#[mutation(name = "test.local.note")]
async fn note(ctx: &AppCtx, input: Note) -> Result<Noted, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Noted {
        text: input.text,
        subject: identity.subject().to_owned(),
        tenant: identity.tenant().map(str::to_owned),
    })
}

#[mutation(name = "test.local.count")]
async fn count(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter((0..3).map(Ok))))
}

#[subscription(name = "test.ticks")]
async fn ticks(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter((0..3).map(Ok))))
}

/// 每 20ms 一个元素；`PRODUCED` 记已产出的个数，取消用例据它证明 producer 在下一个元素边界停下。
const TICK: Duration = Duration::from_millis(20);
static PRODUCED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn produced() -> u64 {
    PRODUCED.load(Ordering::SeqCst)
}

#[subscription(name = "test.local.slow", public)]
async fn slow(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::unfold(
        0_u64,
        |n| async move {
            tokio::time::sleep(TICK).await;
            PRODUCED.fetch_add(1, Ordering::SeqCst);
            Some((Ok(n), n + 1))
        },
    )))
}

static HUNG: AtomicU64 = AtomicU64::new(0);
static HUNG_DROPPED: AtomicU64 = AtomicU64::new(0);

pub(crate) fn hung() -> u64 {
    HUNG.load(Ordering::SeqCst)
}

pub(crate) fn hung_dropped() -> u64 {
    HUNG_DROPPED.load(Ordering::SeqCst)
}

struct CountsDrop;

impl Drop for CountsDrop {
    fn drop(&mut self) {
        HUNG_DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

/// 永不返回的 query：`HUNG` 记已开始执行的次数，future 被丢弃时 `HUNG_DROPPED` 加一，证明取消真的停掉了执行。
#[query(name = "test.local.hang", public)]
async fn hang(_ctx: &AppCtx) -> Result<String, AppErr> {
    let _dropped = CountsDrop;
    HUNG.fetch_add(1, Ordering::SeqCst);
    std::future::pending::<()>().await;
    Ok("never".to_owned())
}

#[subscription(name = "test.local.flood", public)]
async fn flood(_ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter((0..).map(Ok))))
}

/// 登录后才能订阅、永不自行结束的流：守卫在登出后结束它。
#[subscription(name = "test.local.watch")]
async fn watch(ctx: &AppCtx) -> Result<Streamed<u64>, AppErr> {
    ctx.require_identity().await?;
    Ok(Streamed::new(futures_util::stream::pending()))
}

/// 返回流水线交给 task 位置的作用域键：证明 IPC 的 `idempotencyKey` 到了 `Caller`。
#[query(name = "test.local.key")]
async fn local_key(ctx: &AppCtx) -> Result<Option<String>, AppErr> {
    kxed_runtime::procedure::idempotency_key(ctx)
}

#[query(name = "test.key")]
async fn remote_key(ctx: &AppCtx) -> Result<Option<String>, AppErr> {
    kxed_runtime::procedure::idempotency_key(ctx)
}

#[mutation(name = "test.local.internal", internal)]
async fn internal_only(_ctx: &AppCtx) -> Result<String, AppErr> {
    Ok("internal".to_owned())
}
