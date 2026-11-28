//! 提交处换唯一键与互斥键时沿用声明的阶段与处置。声明了 `unique` 与 `exclusive` 的 Task 要求持久存储，同一测试二进制里用显式内存 `TaskService` 的用例会在安装声明时失败，所以这个用例自成一个测试二进制。
#![cfg(feature = "testing")]

use kxed::prelude::*;
use kxed::task::{Exclusive, ExclusivePolicy, Unique, UniquePolicy};
use kxed::testing::TestApp;

#[derive(Serialize, Deserialize)]
struct Restock {
    sku: u64,
}

#[task(
    unique = "restock:{sku}",
    unique_until = "started",
    exclusive = "shelf:{sku}",
    exclusive_policy = "skip"
)]
impl NormalTask for Restock {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

/// `.unique(k)` 与 `.exclusive(k)` 仅替换业务键，保持宏声明的 `UntilStarted` 与 `Skip` 策略不变。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submit_site_keys_keep_the_declared_stage_and_disposition() {
    let loader = kxed::testing::config()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let app = TestApp::start(App::new().config(loader)).await.unwrap();
    let declared = app.app().submit(Restock { sku: 1 }).await;
    let rekeyed = app
        .app()
        .submit(Restock { sku: 2 })
        .unique("restock:2:retry")
        .exclusive("shelf:2:retry")
        .await;
    let submissions = app.submissions::<Restock>();
    app.shutdown().await.unwrap();
    declared.unwrap();
    rekeyed.unwrap();
    let recorded: Vec<_> = submissions
        .iter()
        .map(|submission| (submission.unique.clone(), submission.exclusive.clone()))
        .collect();
    let unique = |key: &str| Some(Unique::new(key, UniquePolicy::UntilStarted).unwrap());
    let exclusive = |key: &str| Some(Exclusive::new(key, ExclusivePolicy::Skip).unwrap());
    assert_eq!(
        recorded,
        [
            (unique("restock:1"), exclusive("shelf:1")),
            (unique("restock:2:retry"), exclusive("shelf:2:retry")),
        ]
    );
}
