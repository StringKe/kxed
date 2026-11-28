#![cfg(feature = "testing")]
//! `drain_tasks` 的报告把死信与普通失败分开计数。带 `dead_letter` 的声明要求持久 Task 存储，独立成一个测试二进制，不进内存存储用例所在的全局声明表。

use kxed::prelude::*;
use kxed::testing::TestApp;

#[derive(Serialize, Deserialize)]
struct Settle;

#[task]
impl NormalTask for Settle {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct Refuse;

#[task]
impl NormalTask for Refuse {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::bad_request("refused"))
    }
}

#[derive(Serialize, Deserialize)]
struct Escalate;

#[task(dead_letter)]
impl NormalTask for Escalate {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::bad_request("escalated"))
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_report_separates_succeeded_failed_and_dead_letters() {
    let app = TestApp::start(App::new()).await.expect("start");
    let ctx = app.app();
    for _ in 0..3 {
        ctx.submit(Settle).await.expect("admit");
    }
    ctx.submit(Refuse).await.expect("admit");
    for _ in 0..2 {
        ctx.submit(Escalate).await.expect("admit");
    }
    let report = app.drain_tasks().await;
    app.shutdown().await.expect("shutdown");
    assert_eq!(
        (report.succeeded, report.failed, report.dead),
        (3, 1, 2),
        "{report:?}"
    );
}
