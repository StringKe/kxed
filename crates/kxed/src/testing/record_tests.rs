use crate::prelude::*;
use crate::testing::{config, TestApp};

fn inputs<T: kxed_runtime::task::TaskSpec>(app: &TestApp) -> Vec<T> {
    let submissions = app.submissions::<T>().into_iter();
    submissions.map(|submission| submission.input).collect()
}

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
    let body = "x".repeat(kxed_runtime::fabric::MAX_PAYLOAD + 1);
    let event = ctx.emit(Oversized { body }).await;
    if task.is_err() && event.is_err() {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::INTERNAL_SERVER_ERROR
    }
}

/// 没有连接加入 topic、买家也不在线，投递照常成功；超过 Fabric 上限的广播被拒。
async fn notify(ctx: AppCtx, Path(order): Path<u64>) -> Result<StatusCode, AppErr> {
    ctx.broadcast(&format!("orders:{order}"), Shipped { order })
        .await?;
    let online = ctx.push("buyer", Shipped { order }).await?;
    let body = "x".repeat(kxed_runtime::fabric::MAX_PAYLOAD + 1);
    let oversized = ctx.broadcast("orders:big", Oversized { body }).await;
    if online || oversized.is_ok() {
        return Ok(StatusCode::INTERNAL_SERVER_ERROR);
    }
    Ok(StatusCode::NO_CONTENT)
}

fn app() -> App {
    App::new().routes(|router| {
        router.post("/ship/{order}", ship);
        router.post("/refused", refused);
        router.post("/notify/{order}", notify);
    })
}

async fn post(app: &TestApp, path: &str) {
    app.post(path).await.assert_status(204);
}

/// 记录按提交与发布顺序保存，按类型取出；被拒的提交与发布不在记录里。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submissions_and_emits_are_recorded_in_order_by_type() {
    let app = TestApp::start(app()).await.unwrap();
    post(&app, "/ship/1").await;
    post(&app, "/ship/2").await;
    post(&app, "/refused").await;
    let ships = inputs::<Ship>(&app);
    let audits = inputs::<Audit>(&app);
    let shipped = app.emitted::<Shipped>();
    let oversized = app.emitted::<Oversized>();
    app.shutdown().await.unwrap();
    assert_eq!(ships, [Ship { order: 1 }, Ship { order: 2 }]);
    let notes: Vec<_> = audits.into_iter().map(|audit| audit.note).collect();
    assert_eq!(notes, ["shipped 1", "shipped 2"]);
    assert_eq!(shipped, [Shipped { order: 1 }, Shipped { order: 2 }]);
    assert!(oversized.is_empty());
}

/// broadcast 按 topic、push 按 uid 取出，按投递顺序；离线的 push 也记录，被拒的广播不在内。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn broadcasts_and_pushes_are_recorded_by_target() {
    let app = TestApp::start(app()).await.unwrap();
    post(&app, "/notify/1").await;
    post(&app, "/notify/2").await;
    let first = app.broadcasts::<Shipped>("orders:1");
    let other = app.broadcasts::<Shipped>("orders:3");
    let oversized = app.broadcasts::<Oversized>("orders:big");
    let pushed = app.pushes::<Shipped>("buyer");
    let stranger = app.pushes::<Shipped>("seller");
    app.shutdown().await.unwrap();
    assert_eq!(first, [Shipped { order: 1 }]);
    assert!(other.is_empty());
    assert!(oversized.is_empty());
    assert_eq!(pushed, [Shipped { order: 1 }, Shipped { order: 2 }]);
    assert!(stranger.is_empty());
}

/// 断言失败的 panic 文本。
fn failure(assertion: impl FnOnce()) -> String {
    let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(assertion));
    let payload = panicked.expect_err("the assertion fails");
    payload
        .downcast_ref::<String>()
        .cloned()
        .unwrap_or_default()
}

/// Event、broadcast 与 push 的按条件断言与 `assert_submitted` 写法相同：有一条满足即通过，失败时按 JSON 列出该目标上的实际记录。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn event_broadcast_and_push_assertions_list_the_records_when_they_fail() {
    let app = TestApp::start(app()).await.unwrap();
    post(&app, "/ship/1").await;
    post(&app, "/notify/2").await;
    app.assert_emitted::<Shipped>(|shipped| shipped.order == 1);
    app.assert_broadcast::<Shipped>("orders:2", |shipped| shipped.order == 2);
    app.assert_pushed::<Shipped>("buyer", |shipped| shipped.order == 2);

    let emitted = failure(|| app.assert_emitted::<Shipped>(|shipped| shipped.order == 9));
    let broadcast = failure(|| app.assert_broadcast::<Shipped>("orders:1", |_| true));
    let pushed = failure(|| app.assert_pushed::<Shipped>("buyer", |shipped| shipped.order == 1));
    let stranger = failure(|| app.assert_pushed::<Shipped>("seller", |_| true));
    app.shutdown().await.unwrap();
    assert!(emitted.contains(r#"{"order":1}"#), "{emitted}");
    assert!(
        broadcast.contains("orders:1") && broadcast.ends_with("none"),
        "{broadcast}"
    );
    assert!(pushed.contains(r#"{"order":2}"#), "{pushed}");
    assert!(
        stranger.contains("seller") && stranger.ends_with("none"),
        "{stranger}"
    );
}

/// 次数断言按类型与目标计数，`assert_nothing_*` 覆盖全部类型与目标；失败时同样列出实际记录。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn event_count_assertions_cover_every_type_and_target() {
    let app = TestApp::start(app()).await.unwrap();
    app.assert_nothing_emitted();
    app.assert_nothing_broadcast();
    app.assert_nothing_pushed();
    post(&app, "/ship/1").await;
    post(&app, "/notify/2").await;
    app.assert_emitted_times::<Shipped>(1);
    app.assert_emitted_times::<Oversized>(0);
    app.assert_broadcast_times::<Shipped>("orders:2", 1);
    app.assert_broadcast_times::<Shipped>("orders:1", 0);
    app.assert_pushed_times::<Shipped>("buyer", 1);

    let times = failure(|| app.assert_emitted_times::<Shipped>(2));
    let pushes = failure(|| app.assert_pushed_times::<Shipped>("buyer", 2));
    let emitted = failure(|| app.assert_nothing_emitted());
    let broadcast = failure(|| app.assert_nothing_broadcast());
    let pushed = failure(|| app.assert_nothing_pushed());
    app.shutdown().await.unwrap();
    assert!(times.contains(r#"{"order":1}"#), "{times}");
    assert!(pushes.contains(r#"{"order":2}"#), "{pushes}");
    assert!(emitted.contains(r#"{"order":1}"#), "{emitted}");
    assert!(
        broadcast.contains("orders:2") && !broadcast.contains("buyer"),
        "{broadcast}"
    );
    assert!(
        pushed.contains("buyer") && !pushed.contains("orders:2"),
        "{pushed}"
    );
}

/// 关掉本进程的 Task 执行面时提交照常接纳并记录，测试只断言提交而不执行 handler。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn submissions_are_recorded_when_execution_is_disabled() {
    let loader = config()
        .with_override("tasks.execution.enabled", false)
        .unwrap();
    let app = TestApp::start(app().config(loader)).await.unwrap();
    post(&app, "/ship/7").await;
    let ships = inputs::<Ship>(&app);
    app.shutdown().await.unwrap();
    assert_eq!(ships, [Ship { order: 7 }]);
}

/// 这里不注册 `SeaOrmPlugin`，没有业务库可沿用，Task 存储显式指向测试直接开事务的同一个文件。
struct WithinApp {
    app: TestApp,
    connection: sea_orm::DatabaseConnection,
    _directory: tempfile::TempDir,
}

impl WithinApp {
    async fn start() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("tasks.sqlite");
        let url = format!("sqlite://{}?mode=rwc", file.display());
        let loader = config()
            .with_override("tasks.storage.url", url.as_str())
            .unwrap();
        let app = TestApp::start(app().config(loader)).await.unwrap();
        let connection = sea_orm::Database::connect(url.as_str()).await.unwrap();
        Self {
            app,
            connection,
            _directory: directory,
        }
    }

    async fn ship(&self, order: u64, commit: bool) {
        let transaction = self.connection.begin_write().await.unwrap();
        let ctx = self.app.app();
        ctx.submit(Ship { order })
            .within(&transaction)
            .await
            .unwrap();
        ctx.emit(Shipped { order })
            .within(&transaction)
            .await
            .unwrap();
        if commit {
            transaction.commit().await.unwrap();
        } else {
            transaction.rollback().await.unwrap();
        }
    }

    /// 等到 `order` 的提交与发布都进记录，返回此刻的全部记录。
    async fn recorded_through(&self, order: u64) -> (Vec<Ship>, Vec<Shipped>) {
        self.app
            .wait_until("the committed submission and event are recorded", |app| {
                inputs::<Ship>(app).contains(&Ship { order })
                    && app.emitted::<Shipped>().contains(&Shipped { order })
            })
            .await;
        (inputs::<Ship>(&self.app), self.app.emitted::<Shipped>())
    }
}

/// `.within(..)` 的提交与发布在事务提交、本进程领取之后进记录，各一条。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_committed_within_is_recorded_once() {
    let within = WithinApp::start().await;
    within.ship(3, true).await;
    let recorded = within.recorded_through(3).await;
    within.app.shutdown().await.unwrap();
    assert_eq!(
        recorded,
        (vec![Ship { order: 3 }], vec![Shipped { order: 3 }])
    );
}

/// 回滚的 `.within(..)` 不进记录：之后提交的那次已经出现，说明回滚的那次早已轮到却不存在。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rolled_back_within_is_never_recorded() {
    let within = WithinApp::start().await;
    within.ship(4, false).await;
    within.ship(5, true).await;
    let recorded = within.recorded_through(5).await;
    within.app.shutdown().await.unwrap();
    assert_eq!(
        recorded,
        (vec![Ship { order: 5 }], vec![Shipped { order: 5 }])
    );
}
