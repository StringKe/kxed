//! Meilisearch 管理类 task 的失败分类：机器类错误整批 `Unavailable`，其余只带错误码，不带引擎回包原文。
//! 用本地 stub 回包，不需要真实服务。

use crate::support::until;
use kxed_core::http::extract::State;
use kxed_core::http::response::{IntoResponse, Response};
use kxed_core::http::{Method, Router, StatusCode, Uri};
use kxed_plugins::search::{
    IndexOperation, IndexSchema, IndexWriter, MeilisearchEngine, OperationOutcome, SearchError,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const SECRET: &str = "field value hunter2";

/// 每个写操作都受理为 task 1，task 1 以 `kind` 类型、`code` 错误码失败。
async fn reply(
    State((kind, code)): State<(&'static str, &'static str)>,
    method: Method,
    uri: Uri,
) -> Response {
    let body = if method != Method::GET {
        json!({"taskUid": 1})
    } else if uri.path() == "/tasks" {
        json!({"results": []})
    } else if uri.path() == "/tasks/1" {
        json!({
            "status": "failed",
            "error": {"code": code, "message": SECRET, "type": kind, "link": SECRET},
        })
    } else {
        json!({"uid": "docs", "primaryKey": "id"})
    };
    (
        StatusCode::ACCEPTED,
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

async fn engine(kind: &'static str, code: &'static str) -> MeilisearchEngine {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let app = Router::new().fallback(reply).with_state((kind, code));
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    MeilisearchEngine::new(&url, "key", Duration::from_secs(5)).unwrap()
}

fn schema() -> IndexSchema {
    IndexSchema::new("docs", "docs", "id").searchable(["title"])
}

type Log = Arc<Mutex<Vec<String>>>;

/// 每个写操作都受理为 task 7，task 7 永远停在 enqueued；非 GET 请求记为 `方法 路径?查询串`。
async fn stalled(State(log): State<Log>, method: Method, uri: Uri) -> Response {
    let body = if method != Method::GET {
        let query = uri.query().unwrap_or_default();
        log.lock()
            .unwrap()
            .push(format!("{method} {}?{query}", uri.path()));
        json!({"taskUid": 7})
    } else if uri.path() == "/tasks/7" {
        json!({"status": "enqueued"})
    } else {
        json!({"uid": "docs", "primaryKey": "id"})
    };
    (
        StatusCode::ACCEPTED,
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

/// 文档写入的 task 等待超时：先尽力取消该 task 再返回 `Unavailable`，重投整批不会在队列里叠加旧 task。
#[tokio::test]
async fn a_timed_out_write_task_is_cancelled() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let app = Router::new().fallback(stalled).with_state(log.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = MeilisearchEngine::new(&url, "key", Duration::from_secs(5))
        .unwrap()
        .with_task_timeout(Duration::from_millis(100));
    for _ in 0..2 {
        let written = engine.upsert("docs", "1", 1, json!({"title": "a"})).await;
        assert_eq!(written, Err(SearchError::Unavailable));
    }
    let log = log.lock().unwrap().clone();
    let posts = log
        .iter()
        .filter(|line| line.starts_with("POST /indexes/docs/documents?"))
        .count();
    let cancels = log
        .iter()
        .filter(|line| *line == "POST /tasks/cancel?uids=7")
        .count();
    assert_eq!((posts, cancels), (2, 2), "{log:?}");
}

async fn serve_stalled() -> (MeilisearchEngine, Log) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let app = Router::new().fallback(stalled).with_state(log.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = MeilisearchEngine::new(&url, "key", Duration::from_secs(5))
        .unwrap()
        .with_task_timeout(Duration::from_secs(5));
    (engine, log)
}

/// 调用方的期限先于 task 等待到期而丢弃写入（relay 本轮截止、停止宽限）：已入队的 task 在后台取消，重投不叠加旧 task。
#[tokio::test]
async fn a_dropped_write_cancels_its_queued_task() {
    let (engine, log) = serve_stalled().await;
    let upsert = vec![IndexOperation::Upsert {
        key: "1".into(),
        version: 1,
        document: json!({"title": "a"}),
    }];
    let logged = |entry: &'static str| {
        let log = log.clone();
        move || {
            log.lock()
                .unwrap()
                .iter()
                .any(|line| line.starts_with(entry))
        }
    };
    tokio::select! {
        _ = engine.upsert_batch("docs", upsert) => panic!("the task never finishes"),
        () = until("the task to be queued", logged("POST /indexes/docs/documents?")) => {}
    }
    until(
        "the queued task to be cancelled",
        logged("POST /tasks/cancel?uids=7"),
    )
    .await;
    let log = log.lock().unwrap().clone();
    let posts = log
        .iter()
        .filter(|line| line.starts_with("POST /indexes/docs/documents?"))
        .count();
    assert_eq!(posts, 1, "{log:?}");
}

/// 与 `stalled` 相同，但取消请求在 500ms 后才应答；请求到达时即记录。
async fn slow_cancel(State(log): State<Log>, method: Method, uri: Uri) -> Response {
    if uri.path() != "/tasks/cancel" {
        return stalled(State(log), method, uri).await;
    }
    let query = uri.query().unwrap_or_default();
    log.lock()
        .unwrap()
        .push(format!("{method} {}?{query}", uri.path()));
    tokio::time::sleep(Duration::from_millis(500)).await;
    (
        StatusCode::ACCEPTED,
        [("content-type", "application/json")],
        json!({"taskUid": 9}).to_string(),
    )
        .into_response()
}

/// task 等待超时后的取消请求途中，外层期限先到而丢弃写入：取消在后台补发，不随同步路径一起丢失。
#[tokio::test]
async fn a_cancel_dropped_in_flight_is_sent_again() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let app = Router::new().fallback(slow_cancel).with_state(log.clone());
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let engine = MeilisearchEngine::new(&url, "key", Duration::from_secs(5))
        .unwrap()
        .with_task_timeout(Duration::from_millis(100));
    let cancels = || {
        log.lock()
            .unwrap()
            .iter()
            .filter(|line| *line == "POST /tasks/cancel?uids=7")
            .count()
    };
    // 取消请求到达 stub 时丢弃写入：stub 500ms 后才应答，此刻取消必然仍在途。
    tokio::select! {
        _ = engine.upsert("docs", "1", 1, json!({"title": "a"})) => {
            panic!("the cancel request is still in flight")
        }
        () = until("the cancel request to arrive", || cancels() == 1) => {}
    }
    until("the cancel to be sent again", || cancels() >= 2).await;
}

/// 新增 task 用掉大半期限后删除 task 卡住：两类 task 共用一个 `task_timeout`，整次写入不按 task 个数叠加期限。
#[tokio::test]
async fn upsert_and_delete_tasks_share_one_wait_budget() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let log = Log::default();
    let started = Arc::new(Mutex::new(None::<Instant>));
    let app = Router::new()
        .fallback(slow_upsert)
        .with_state((log.clone(), started));
    tokio::spawn(async move { crate::serve_router(listener, app).await });
    let request_timeout = Duration::from_secs(5);
    let task_timeout = Duration::from_millis(400);
    let engine = MeilisearchEngine::new(&url, "key", request_timeout)
        .unwrap()
        .with_task_timeout(task_timeout);
    let ops = vec![
        IndexOperation::Upsert {
            key: "1".into(),
            version: 1,
            document: json!({"title": "a"}),
        },
        IndexOperation::Delete {
            key: "2".into(),
            version: 1,
        },
    ];
    let begun = Instant::now();
    assert_eq!(
        engine.upsert_batch("docs", ops).await,
        Err(SearchError::Unavailable)
    );
    // 要区分的是按 task 超时放弃与等满请求超时。
    let elapsed = begun.elapsed();
    let bound = kxed_core::testing::geometric_midpoint(task_timeout, request_timeout);
    assert!(elapsed >= task_timeout && elapsed < bound, "{elapsed:?}");
    let log = log.lock().unwrap().clone();
    assert!(
        log.iter().any(|line| line == "POST /tasks/cancel?uids=8"),
        "{log:?}"
    );
}

/// 新增受理为 task 7，150ms 后成功；删除受理为 task 8，永远停在 enqueued；非 GET 请求记为 `方法 路径?查询串`。
async fn slow_upsert(
    State((log, started)): State<(Log, Arc<Mutex<Option<Instant>>>)>,
    method: Method,
    uri: Uri,
) -> Response {
    let body = if method != Method::GET {
        let query = uri.query().unwrap_or_default();
        log.lock()
            .unwrap()
            .push(format!("{method} {}?{query}", uri.path()));
        let task = if uri.path().ends_with("/delete-batch") {
            8
        } else {
            7
        };
        json!({"taskUid": task})
    } else if uri.path() == "/tasks/7" {
        let first = *started.lock().unwrap().get_or_insert_with(Instant::now);
        let done = first.elapsed() >= Duration::from_millis(150);
        json!({"status": if done { "succeeded" } else { "processing" }})
    } else if uri.path() == "/tasks/8" {
        json!({"status": "enqueued"})
    } else {
        json!({"uid": "docs", "primaryKey": "id"})
    };
    (
        StatusCode::ACCEPTED,
        [("content-type", "application/json")],
        body.to_string(),
    )
        .into_response()
}

#[tokio::test]
async fn machine_task_failures_are_unavailable() {
    for kind in ["internal", "system"] {
        let engine = engine(kind, "no_space_left_on_device").await;
        let unavailable = Some(SearchError::Unavailable);
        assert_eq!(engine.ensure_index(&schema()).await.err(), unavailable);
        assert_eq!(engine.delete_index("docs").await.err(), unavailable);
        let swapped = engine.swap_alias("docs", "docs__1").await;
        assert_eq!(swapped.err(), unavailable, "{kind}");
    }
}

#[tokio::test]
async fn other_task_failures_carry_only_the_error_code() {
    let engine = engine("invalid_request", "invalid_settings_searchable_attributes").await;
    let expected = |operation: &str| {
        Some(SearchError::Engine(format!(
            "meilisearch {operation} task failed with code invalid_settings_searchable_attributes"
        )))
    };
    let ensured = engine.ensure_index(&schema()).await;
    assert_eq!(ensured.err(), expected("ensure_index"));
    let deleted = engine.delete_index("docs").await;
    assert_eq!(deleted.err(), expected("delete_index"));
    let swapped = engine.swap_alias("docs", "docs__1").await;
    assert_eq!(swapped.err(), expected("swap_alias"));
}

#[tokio::test]
async fn rejected_documents_keep_the_raw_reply_out_of_the_outcome() {
    let engine = engine("invalid_request", "invalid_document_fields").await;
    let outcome = engine
        .upsert("docs", "1", 1, json!({"title": "a"}))
        .await
        .unwrap();
    let reason = match outcome {
        OperationOutcome::Failed(reason) => reason,
        other => panic!("expected a failed outcome, got {other:?}"),
    };
    assert!(reason.contains("invalid_document_fields"), "{reason}");
    assert!(!reason.contains("hunter2"), "{reason}");
}
