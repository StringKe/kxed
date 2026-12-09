//! procedure 的 dispatch、task 与 resident 位置：执行进程按发起人重跑授权，任务只回给发起人，resident key 按租户隔离。
#![cfg(feature = "testing")]

use kxed::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed::http::RequestContext;
use kxed::identity::{GuardName, Identity};
use kxed::prelude::*;
use kxed::testing::TestApp;
use kxed_runtime::procedure::{find, Caller, WireOutput};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

static REVOKED: AtomicBool = AtomicBool::new(false);

struct PositionsAuthorizer;

impl Authorizer for PositionsAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = request.principal.id() != "eve"
                && !REVOKED.load(Ordering::SeqCst)
                && matches!(request.action.as_str(), "order.import" | "report.render");
            if allowed {
                Ok(AuthzDecision::allow(vec!["positions".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
struct ImportFile {
    #[garde(range(max = 1000))]
    rows: u32,
}

#[derive(Debug, PartialEq, Serialize, Deserialize, ToSchema)]
struct ImportReport {
    rows: u32,
    by: String,
    actor: Option<String>,
}

#[mutation(permission = "order.import", task(queue = "imports"))]
async fn import_orders(ctx: &AppCtx, input: ImportFile) -> Result<ImportReport, AppErr> {
    let who = ctx.require_identity().await?;
    Ok(ImportReport {
        rows: input.rows,
        by: who.subject().to_owned(),
        actor: kxed::audit::current_actor().id().map(ToOwned::to_owned),
    })
}

#[query(permission = "report.render", dispatch)]
async fn render_report(ctx: &AppCtx, input: ImportFile) -> Result<String, AppErr> {
    let who = ctx.require_identity().await?;
    Ok(format!("{}:{}", who.subject(), input.rows))
}

#[derive(Default)]
struct Counter {
    hits: u64,
}

#[resident(name = "test.counter")]
impl Resident for Counter {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, AppErr> {
        Ok(Self::default())
    }
}

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
struct Hit {
    #[garde(length(min = 1, max = 64))]
    room: String,
}

#[mutation(permission = "order.import", resident(Counter, key = "room"))]
async fn hit(_ctx: &AppCtx, counter: &mut Counter, _input: Hit) -> Result<u64, AppErr> {
    counter.hits += 1;
    Ok(counter.hits)
}

#[derive(Serialize, Deserialize, garde::Validate, ToSchema)]
struct Visit {
    #[garde(skip)]
    room: String,
}

#[mutation(permission = "order.import", resident(Counter, key = "room"))]
async fn visit(_ctx: &AppCtx, counter: &mut Counter, _input: Visit) -> Result<u64, AppErr> {
    counter.hits += 1;
    Ok(counter.hits)
}

async fn start() -> TestApp {
    let authorizer: Arc<dyn Authorizer> = Arc::new(PositionsAuthorizer);
    let key = serde_json::json!(
        "ASdJc5G/2QMhR3mTse8JI0FnidPxHzlDYYfZ8xEvSWOB58kzEX9Zg+HHORNxr4njwScJU7Gf+cMhB1mzke/JIw=="
    );
    let loader = kxed::testing::config()
        .with_override("app.key", key)
        .unwrap();
    TestApp::start(App::new().config(loader).provide(authorizer))
        .await
        .unwrap()
}

fn guard() -> GuardName {
    GuardName::new("user").unwrap()
}

fn user(app: &TestApp, subject: &str, tenant: &str) -> AppCtx {
    let request = RequestContext::new("request", app.app().app_state());
    let identity = Identity::new(guard(), subject, "session")
        .unwrap()
        .with_tenant(tenant)
        .unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

async fn by_name(
    ctx: &AppCtx,
    name: &str,
    input: serde_json::Value,
) -> Result<serde_json::Value, AppErr> {
    let registration = find(name).expect("builtin procedure is registered");
    match (registration.call)(ctx.clone(), Caller::in_process(), input).await? {
        WireOutput::Value(value) => Ok(value),
        WireOutput::Stream(_) => panic!("{name} does not stream"),
    }
}

async fn settled(ctx: &AppCtx, task: &str) -> serde_json::Value {
    let input = serde_json::json!({ "task": task });
    loop {
        let view = by_name(ctx, "task.status", input.clone()).await.unwrap();
        if view["status"] != "queued"
            && view["status"] != "running"
            && view["status"] != "scheduled"
        {
            return view;
        }
        tokio::task::yield_now().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_task_runs_as_the_caller_and_answers_only_the_caller() {
    REVOKED.store(false, Ordering::SeqCst);
    let app = start().await;
    let ann = user(&app, "ann", "acme");
    let task = ann
        .call(import_orders, ImportFile { rows: 3 })
        .await
        .unwrap();
    let view = tokio::time::timeout(kxed::testing::EVENT_LIMIT, settled(&ann, task.as_str()))
        .await
        .unwrap();
    assert_eq!(view["status"], "succeeded", "{view}");
    assert_eq!(
        view["output"],
        serde_json::json!({ "rows": 3, "by": "ann", "actor": "ann" })
    );

    let bob = user(&app, "bob", "acme");
    let other = by_name(
        &bob,
        "task.status",
        serde_json::json!({ "task": task.as_str() }),
    )
    .await
    .unwrap_err();
    assert_eq!(other.status(), StatusCode::NOT_FOUND);
    let forged = by_name(&ann, "task.status", serde_json::json!({ "task": "x.y" }))
        .await
        .unwrap_err();
    assert_eq!(forged.status(), StatusCode::NOT_FOUND);
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_permission_removed_while_queued_refuses_the_run() {
    REVOKED.store(false, Ordering::SeqCst);
    let app = start().await;
    let ann = user(&app, "ann", "acme");
    let tasks = ann.tasks().unwrap();
    tasks.pause_queue("imports").await.unwrap();
    let task = ann
        .call(import_orders, ImportFile { rows: 1 })
        .await
        .unwrap();
    REVOKED.store(true, Ordering::SeqCst);
    tasks.resume_queue("imports").await.unwrap();
    let view = tokio::time::timeout(kxed::testing::EVENT_LIMIT, settled(&ann, task.as_str()))
        .await
        .unwrap();
    REVOKED.store(false, Ordering::SeqCst);
    assert_eq!(view["status"], "failed", "{view}");
    assert_eq!(
        view["error"],
        serde_json::json!({ "status": 403, "code": "forbidden" })
    );
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_receiving_process_refuses_before_sending() {
    let app = start().await;
    let eve = user(&app, "eve", "acme");
    let task = eve
        .call(import_orders, ImportFile { rows: 1 })
        .await
        .unwrap_err();
    assert_eq!(task.status(), StatusCode::FORBIDDEN);
    let report = eve
        .call(render_report, ImportFile { rows: 1 })
        .await
        .unwrap_err();
    assert_eq!(report.status(), StatusCode::FORBIDDEN);
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dispatch_runs_the_body_with_the_caller_identity() {
    REVOKED.store(false, Ordering::SeqCst);
    let app = start().await;
    let ann = user(&app, "ann", "acme");
    assert_eq!(
        ann.call(render_report, ImportFile { rows: 7 })
            .await
            .unwrap(),
        "ann:7"
    );
    app.shutdown().await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn resident_keys_are_scoped_by_tenant() {
    REVOKED.store(false, Ordering::SeqCst);
    let app = start().await;
    let acme = user(&app, "ann", "acme");
    let globex = user(&app, "ann", "globex");
    let room = || Hit {
        room: "lobby".into(),
    };
    assert_eq!(acme.call(hit, room()).await.unwrap(), 1);
    assert_eq!(acme.call(hit, room()).await.unwrap(), 2);
    assert_eq!(globex.call(hit, room()).await.unwrap(), 1);
    let long = acme
        .call(
            hit,
            Hit {
                room: "r".repeat(64),
            },
        )
        .await
        .unwrap();
    assert_eq!(long, 1);
    app.shutdown().await.unwrap();
}

/// id 是 `<租户>:<key>`，总长受 `MAX_RESIDENT_ID_BYTES`（256 字节）约束：恰好 256 字节可用，多一字节是 400 `resident_invalid_id`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_resident_id_over_the_byte_limit_is_a_bad_request() {
    REVOKED.store(false, Ordering::SeqCst);
    let app = start().await;
    let acme = user(&app, "ann", "acme");
    let room = |bytes: usize| Visit {
        room: "r".repeat(bytes),
    };
    let fits = kxed::limits::MAX_RESIDENT_ID_BYTES - "acme:".len();
    assert_eq!(acme.call(visit, room(fits)).await.unwrap(), 1);
    let refused = acme.call(visit, room(fits + 1)).await.unwrap_err();
    assert_eq!(refused.status(), StatusCode::BAD_REQUEST);
    assert_eq!(refused.code(), Some("resident_invalid_id"));
    app.shutdown().await.unwrap();
}
