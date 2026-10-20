#![cfg(all(feature = "testing", feature = "cache"))]
//! 命令单实例（运维命令教程「写一条命令」的 `run_exclusive` 写法）：另一个实例持锁期间运行以 69 退出、带业务 code，
//! 锁释放后立即可以再运行。同一进程一次只能启动一个 App，测试经共用的 `Cache` 句柄持锁，代表另一个命令进程；两个真实进程经 Redis 互斥见 `cli_exclusive_redis.rs`。

use kxed::command::Record;
use kxed::config::ConfigLoader;
use kxed::plugins::cache::{AppCtxCache, Cache, CachePlugin};
use kxed::prelude::*;
use kxed::serde_json::{self, Value};
use kxed::testing::{CommandOutcome, PluginHarness, UNTESTED_LEASE};
use std::sync::Arc;

const LOCK_KEY: &str = "orders:reconcile";

/// 对账订单，同一时刻只跑一份。
#[derive(Command)]
#[command(name = "orders reconcile")]
struct ReconcileOrders;

impl Command for ReconcileOrders {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let Some(orders) = ctx
            .cache()?
            .run_exclusive(LOCK_KEY, UNTESTED_LEASE, || async {
                Ok::<_, AppErr>(3_u64)
            })
            .await?
        else {
            return Err(
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "already running")
                    .with_code("orders_reconcile_busy"),
            );
        };
        Ok(Record::new().field("orders", orders).into())
    }
}

/// 每次运行注入测试持有的同一个 `Cache`，代替各自注册 `CachePlugin`。
async fn call(cache: &Arc<Cache>, argv: &[&str]) -> CommandOutcome {
    let loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .expect("override");
    App::new()
        .without_logging()
        .config(loader)
        .provide(cache.as_ref().clone())
        .call(argv.iter().copied())
        .await
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn a_run_exits_69_while_another_instance_holds_the_lock() {
    let mut harness = PluginHarness::new()
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let cache = harness.state::<Cache>().unwrap();
    let other = cache
        .try_lock(LOCK_KEY, UNTESTED_LEASE)
        .await
        .unwrap()
        .expect("the other instance takes the lock");

    let busy = call(&cache, &["orders", "reconcile"]).await;
    assert_eq!(busy.code, 69, "{}", busy.stderr);
    assert!(busy.stdout.is_empty(), "{}", busy.stdout);
    assert!(busy.stderr.contains("already running"), "{}", busy.stderr);
    let json = call(&cache, &["orders", "reconcile", "--json"]).await;
    assert_eq!(json.code, 69, "{}", json.stderr);
    let document: Value =
        serde_json::from_str(json.stderr.trim()).expect("stderr is one JSON document");
    assert_eq!(
        document["error"]["code"], "orders_reconcile_busy",
        "{document}"
    );

    assert!(other.release().await.unwrap());
    let again = call(&cache, &["orders", "reconcile", "--json"]).await;
    assert_eq!(again.code, 0, "the lock was released: {}", again.stderr);
    let result: Value = serde_json::from_str(&again.stdout).expect("the result is written");
    assert_eq!(result["orders"], 3, "{result}");
    let next = call(&cache, &["orders", "reconcile"]).await;
    assert_eq!(
        next.code, 0,
        "run_exclusive released its lock when the run finished: {}",
        next.stderr
    );
    harness.shutdown().await.unwrap();
}
