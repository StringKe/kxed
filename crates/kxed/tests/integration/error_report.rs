//! `App::report_errors`：5xx、handler panic、`ctx.report`、失败结算的 Task、panic 的 Task 与失败的 Event 订阅者各产生一条事件，
//! `dont_report` 按 code 过滤，`report_sample` 越界时预检与启动给出同一结论。

use crate::transport_limits::{http_get, split_response};
use kxed::prelude::*;
use kxed::report::{ErrorEvent, ErrorOrigin};
use kxed::task::{TaskFailure, TaskOutcome, TaskSpec};
use kxed_core::testing::EVENT_LIMIT;
use std::net::SocketAddr;
use tokio::sync::mpsc;

#[derive(Serialize, Deserialize)]
struct ErrorReportDoomed;

// 不声明 dead_letter：同一测试 binary 里用进程内 Task 存储的 harness 会安装全部声明，死信要求持久存储。
#[task(max_input = 64, max_result = 64, retry = "none")]
impl NormalTask for ErrorReportDoomed {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Err("always fails".to_owned())
    }
}

#[derive(Serialize, Deserialize)]
struct ErrorReportPanics;

#[task(max_input = 64, max_result = 64, retry = "none")]
impl NormalTask for ErrorReportPanics {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        panic!("reported task fuse");
    }
}

#[event]
struct ErrorReportFailed {
    order: u32,
}

#[on(ErrorReportFailed)]
async fn reject_order(event: ErrorReportFailed) -> Result<(), AppErr> {
    Err(AppErr::internal(format!("order {} rejected", event.order)))
}

fn explode(fuse: bool) -> &'static str {
    if fuse {
        panic!("reported handler fuse");
    }
    "unreachable"
}

fn reporting_app(events: mpsc::UnboundedSender<ErrorEvent>) -> App {
    App::new()
        .config(crate::ephemeral::config())
        .report_errors(move |event: &ErrorEvent| {
            let _ = events.send(event.clone());
        })
        .dont_report(["conflict"])
        .routes(|router| {
            router.get("/orders/{id}", || async {
                Err::<&str, _>(
                    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "database is down")
                        .with_code("orders_unavailable"),
                )
            });
            router.get("/conflict", || async {
                Err::<&str, _>(
                    AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, "expected")
                        .with_code("conflict"),
                )
            });
            router.get("/broken", || async {
                Err::<&str, _>(AppErr::internal("row 7 of customer 42"))
            });
            router.get("/explode", || async { explode(true) });
            // 上游故障后降级返回缓存值：请求成功，失败由业务自己上报。
            router.get("/degraded", |ctx: AppCtx| async move {
                let upstream =
                    AppErr::new(StatusCode::BAD_GATEWAY, "x").with_code("upstream_unavailable");
                ctx.report(&upstream);
                "cached"
            });
        })
}

async fn next(events: &mut mpsc::UnboundedReceiver<ErrorEvent>) -> ErrorEvent {
    tokio::time::timeout(EVENT_LIMIT, events.recv())
        .await
        .expect("error event in time")
        .expect("reporter channel open")
}

async fn get(addr: SocketAddr, path: &str, request_id: &str) -> u16 {
    let headers = format!("x-request-id: {request_id}\r\n");
    split_response(&http_get(addr, path, &headers).await).0
}

fn http_route(event: &ErrorEvent) -> Option<&str> {
    match &event.source {
        ErrorOrigin::Http { route, .. } => Some(route),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_errors_and_handler_panics_are_reported_once_each() {
    let (sender, mut events) = mpsc::unbounded_channel();
    let running = reporting_app(sender).start().await.expect("start");
    let metrics = http_get(running.http, "/metrics", "").await;
    assert!(
        metrics.contains("\nkxed_error_report_dropped_total 0\n"),
        "{metrics}"
    );

    assert_eq!(get(running.http, "/conflict", "report-conflict").await, 500);
    assert_eq!(get(running.http, "/orders/7", "report-orders").await, 500);
    let reported = next(&mut events).await;
    assert_eq!(
        reported.source,
        ErrorOrigin::Http {
            method: "GET".to_owned(),
            route: "/orders/{id}".to_owned(),
            status: 500,
        }
    );
    assert_eq!(reported.code.as_deref(), Some("orders_unavailable"));
    assert_eq!(reported.request_id.as_deref(), Some("report-orders"));
    assert_eq!(reported.location, None, "an explicit status has no origin");

    // 没有 code 的 500 靠源码位置定位；`internal` 的原文可能含业务数据，不进事件。
    assert_eq!(get(running.http, "/broken", "report-broken").await, 500);
    let broken = next(&mut events).await;
    assert_eq!(http_route(&broken), Some("/broken"), "{broken:?}");
    assert_eq!(broken.code, None);
    let origin = broken.location.as_deref().expect("internal error origin");
    assert!(origin.contains("error_report.rs:"), "{origin}");
    assert!(!format!("{broken:?}").contains("customer 42"), "{broken:?}");

    assert_eq!(get(running.http, "/explode", "report-panic").await, 500);
    let panicked = next(&mut events).await;
    assert_eq!(panicked.source, ErrorOrigin::Panic { surface: "http" });
    let at = panicked.location.as_deref().expect("panic location");
    assert!(at.contains("error_report.rs"), "{at}");
    assert_eq!(panicked.request_id.as_deref(), Some("report-panic"));
    // 下一条若是 /explode 的 Http 事件，说明 panic 产生的 500 被重复上报。
    assert_eq!(get(running.http, "/orders/8", "report-after").await, 500);
    let after = next(&mut events).await;
    assert_eq!(http_route(&after), Some("/orders/{id}"), "{after:?}");
    assert_eq!(after.request_id.as_deref(), Some("report-after"));

    // 业务上报只产生 `Reported`：下一条若是 /degraded 的 Http 事件，说明成功响应也被上报。
    assert_eq!(get(running.http, "/degraded", "report-degraded").await, 200);
    let degraded = next(&mut events).await;
    assert_eq!(degraded.source, ErrorOrigin::Reported);
    assert_eq!(degraded.code.as_deref(), Some("upstream_unavailable"));
    assert_eq!(degraded.request_id.as_deref(), Some("report-degraded"));
    let at = degraded.location.as_deref().expect("report location");
    assert!(at.contains("error_report.rs:"), "{at}");
    assert_eq!(get(running.http, "/orders/9", "report-last").await, 500);
    let last = next(&mut events).await;
    assert_eq!(http_route(&last), Some("/orders/{id}"), "{last:?}");
    running.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_task_and_a_failing_subscriber_are_reported() {
    let (sender, mut events) = mpsc::unbounded_channel();
    let running = reporting_app(sender).start().await.expect("start");
    let _handle = running.submit(ErrorReportDoomed).await.expect("submit");
    let failed_task = next(&mut events).await;
    assert_eq!(
        failed_task.source,
        ErrorOrigin::Task {
            name: <ErrorReportDoomed as TaskSpec>::NAME.to_owned(),
            status: "failed",
        }
    );

    // panic 结算的 failed 若再报一条 Task，会排在下一个任务的事件之前。
    let handle = running.submit(ErrorReportPanics).await.expect("submit");
    let panicked = next(&mut events).await;
    assert_eq!(panicked.source, ErrorOrigin::Panic { surface: "task" });
    let at = panicked.location.as_deref().expect("panic location");
    assert!(at.contains("error_report.rs"), "{at}");
    let outcome = tokio::time::timeout(EVENT_LIMIT, handle.outcome())
        .await
        .expect("panicked task settles in time");
    assert!(
        matches!(
            outcome.as_deref(),
            Ok(TaskOutcome::Failed(TaskFailure::Panic))
        ),
        "{outcome:?}"
    );
    let _handle = running.submit(ErrorReportDoomed).await.expect("submit");
    let after = next(&mut events).await;
    assert_eq!(after.source, failed_task.source, "{after:?}");

    running
        .emit(ErrorReportFailed { order: 3 })
        .await
        .expect("emit");
    let failed = next(&mut events).await;
    assert!(
        matches!(&failed.source, ErrorOrigin::Event { name, .. } if name == "ErrorReportFailed"),
        "{failed:?}"
    );
    running.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn a_sample_outside_zero_to_one_fails_the_check_and_the_start_alike() {
    let app = || {
        App::new()
            .config(crate::ephemeral::config())
            .report_sample(1.5)
    };
    let report = app().check_config();
    assert!(!report.is_ok(), "{report}");
    assert!(
        report.to_string().contains("App::report_sample"),
        "{report}"
    );
    let error = match app().start().await {
        Ok(_) => panic!("an out-of-range sample must not start"),
        Err(error) => error.to_string(),
    };
    assert!(error.contains("App::report_sample"), "{error}");
}
