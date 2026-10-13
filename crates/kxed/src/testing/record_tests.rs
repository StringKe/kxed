use crate::prelude::*;
use crate::testing::{config, TestApp};

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Ship {
    order: u64,
}

#[task(max_input = 64)]
impl NormalTask for Ship {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Audit {
    note: String,
}

#[task(max_input = 64)]
impl NormalTask for Audit {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[event]
#[derive(Debug, PartialEq)]
struct Shipped {
    order: u64,
}

#[event]
struct Oversized {
    body: String,
}

async fn ship(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.submit(Ship { order }).await?;
    let note = format!("shipped {order}");
    ctx.submit(Audit { note }).await?;
    ctx.emit(Shipped { order }).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 输入超过 `max_input` 的提交与超过 Fabric 上限的事件都被拒绝，两者都不该进记录。
async fn refused(ctx: AppCtx) -> StatusCode {
    let note = "x".repeat(256);
    let task = ctx.submit(Audit { note }).await;
    let body = "x".repeat(kxed_fabric::MAX_PAYLOAD + 1);
    let event = ctx.emit(Oversized { body }).await;
    if task.is_err() && event.is_err() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

fn app() -> App {
    App::new().routes(|router| {
        router.post("/ship/{order}", ship);
        router.post("/refused", refused);
    })
}

async fn post(app: &TestApp, path: &str) {
    let response = app.post(path).send().await.unwrap();
    assert_eq!(response.status().as_u16(), 204, "{path}");
}

/// 记录按提交与发布顺序保存，按类型取出；被拒的提交与发布不在记录里。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submissions_and_emits_are_recorded_in_order_by_type() {
    let app = TestApp::start(app()).await.unwrap();
    post(&app, "/ship/1").await;
    post(&app, "/ship/2").await;
    post(&app, "/refused").await;
    let ships = app.submitted::<Ship>();
    let audits = app.submitted::<Audit>();
    let shipped = app.emitted::<Shipped>();
    let oversized = app.emitted::<Oversized>();
    app.shutdown().await.unwrap();
    assert_eq!(ships, [Ship { order: 1 }, Ship { order: 2 }]);
    let notes: Vec<_> = audits.into_iter().map(|audit| audit.note).collect();
    assert_eq!(notes, ["shipped 1", "shipped 2"]);
    assert_eq!(shipped, [Shipped { order: 1 }, Shipped { order: 2 }]);
    assert!(oversized.is_empty());
}

/// 关掉本进程的 Task 执行面时提交照常接纳并记录，测试只断言提交而不执行 handler。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submissions_are_recorded_when_execution_is_disabled() {
    let loader = config()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let app = TestApp::start(app().config(loader)).await.unwrap();
    post(&app, "/ship/7").await;
    let ships = app.submitted::<Ship>();
    app.shutdown().await.unwrap();
    assert_eq!(ships, [Ship { order: 7 }]);
}
