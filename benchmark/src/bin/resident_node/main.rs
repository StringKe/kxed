//! Resident 多进程 harness 的被测进程：一个普通 `kxed::App`，声明一个 `Counter`
//! Resident，状态经 `KXED_RESIDENT_STORE` 目录里的文件「存储」重建，接管后计数
//! 必须从存储值延续；写入按 fence 做 CAS，旧 owner 的迟到写入因此被拒绝。

mod account;
mod routes;
mod store;

use kxed::prelude::*;
use std::path::PathBuf;
use std::time::Duration;

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
enum CounterCall {
    Increment,
    /// 只读当前值，不写存储：接任者只激活不写时 fence 仍要挡住前任的迟到写入。
    Read,
    /// 阻塞到 orchestrator 放行或到达 `millis` 上限之后再写存储：用来把一次
    /// handler 拉长到跨越冻结与接管窗口。
    Block {
        millis: u64,
    },
}

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
struct CounterReply {
    pid: u32,
    value: u64,
    fence: u64,
}

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
struct CounterError(String);

struct Counter {
    value: u64,
}

#[kxed::resident(
    namespace = "kxed.bench.counter",
    call = CounterCall,
    reply = CounterReply,
    error = CounterError,
    max_call = 64,
    max_reply = 128,
    idle = "0s",
)]
impl Resident for Counter {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, CounterError>> {
        Box::pin(async move {
            // fencing 写在读之前：只读不写的新 owner 挡不住前任带旧 fence 的迟到写入（RESIDENT.md 第 3 节）。
            match store::fence_and_read(ctx.id().as_str(), ctx.fence()).map_err(CounterError)? {
                Some(value) => Ok(Counter { value }),
                None => Err(stale(&ctx)),
            }
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: CounterCall,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<CounterReply, CounterError>> {
        Box::pin(async move {
            store::enter_handle();
            if let CounterCall::Read = call {
                return Ok(CounterReply {
                    pid: std::process::id(),
                    value: self.value,
                    fence: ctx.fence(),
                });
            }
            if let CounterCall::Block { millis } = call {
                // `block_in_place` 而不是 `sleep`：call_timeout 只能丢弃 pending
                // 的 future，丢不掉同步阻塞。调用方那边必然先超时拿到 504，这次
                // handler 是否跑完、写入是否被拒只能从 `/probe` 与 `/stored` 看。
                kxed::tokio::task::block_in_place(|| {
                    store::gate(ctx.id().as_str(), Duration::from_millis(millis));
                });
            }
            let next = self.value + 1;
            if !store::commit(ctx.id().as_str(), ctx.fence(), next).map_err(CounterError)? {
                ctx.supersede();
                return Err(stale(ctx));
            }
            self.value = next;
            Ok(CounterReply {
                pid: std::process::id(),
                value: self.value,
                fence: ctx.fence(),
            })
        })
    }
}

fn stale(ctx: &ResidentCtx) -> CounterError {
    CounterError(format!(
        "fence {} is older than the stored fence",
        ctx.fence()
    ))
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    kxed_bench::require_release_build();
    kxed_bench::init_app_logging();
    let root = std::env::var_os("KXED_RESIDENT_STORE")
        .map(PathBuf::from)
        .expect("KXED_RESIDENT_STORE must point at a shared directory");
    store::install(root)?;
    if let Some(upstream) = std::env::var_os("KXED_ACCOUNT_UPSTREAM") {
        let upstream = upstream
            .to_str()
            .and_then(|text| text.parse().ok())
            .expect("KXED_ACCOUNT_UPSTREAM must be a socket address");
        account::install(upstream);
    }
    App::new()
        .runtime_config(RuntimeConfig::load()?)
        .routes(|router| {
            router.route("/counter/{id}", post(routes::increment));
            router.route("/block/{id}", post(routes::block));
            router.route("/release/{id}", post(routes::release));
            router.route("/read/{id}", post(routes::read));
            router.route("/account/{id}", post(routes::account));
            router.route("/stored/{id}", get(routes::stored));
            router.route("/probe", get(routes::probe));
        })
        .run()
        .await
}
