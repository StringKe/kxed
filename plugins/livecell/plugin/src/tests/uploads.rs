use crate::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{
    ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LivecellLimits, LivecellRuntime,
    RenderCtx, UploadHandler, UploadedFile, PROTOCOL_VERSION,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceExt;

struct Plain;

impl LiveComponent for Plain {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> kxed_livecell::LiveResult {
        Ok(())
    }

    fn render(&self, _: RenderCtx<'_>) -> Html {
        Html::text("plain")
    }
}

/// 票据上限设为 1：任何一条没有归还票据的失败路径都会让下一次上传被拒。
struct Uploads {
    running: RunningPluginHarness,
    router: Router,
    runtime: LivecellRuntime,
    discarded: Arc<Mutex<Vec<String>>>,
    stalled: Arc<Notify>,
    release: Arc<Notify>,
}

impl Uploads {
    async fn boot() -> Self {
        Self::boot_with(LivecellLimits::default()).await
    }

    async fn boot_with(limits: LivecellLimits) -> Self {
        let discarded: Arc<Mutex<Vec<String>>> = Arc::default();
        let stalled = Arc::new(Notify::new());
        let release = Arc::new(Notify::new());
        let livecell = LivecellPlugin::with_limits(limits).unwrap();
        let runtime = livecell.runtime();
        runtime.page("/upload", || Plain).unwrap();
        let racer = runtime.clone();
        let entered = stalled.clone();
        let gate = release.clone();
        let sink = discarded.clone();
        let handler = UploadHandler::new(move |request| {
            let racer = racer.clone();
            let entered = entered.clone();
            let gate = gate.clone();
            async move {
                match request.name.as_str() {
                    "broken.txt" => return Err(LiveError::internal("disk full")),
                    "busy.txt" => return Err(LiveError::unavailable("writer slots full")),
                    "stall.txt" => {
                        entered.notify_one();
                        gate.notified().await;
                    }
                    "raced.txt" => {
                        let _ = racer.drop_page(&request.page).await;
                    }
                    _ => {}
                }
                Ok(UploadedFile {
                    token: format!("stored/{}", request.name),
                    name: request.name,
                    content_type: request.content_type,
                    size: request.bytes.len() as u64,
                })
            }
        })
        .on_discard(move |file, _viewer| {
            sink.lock().unwrap().push(file.token);
            async { Ok(()) }
        });
        runtime.set_upload_handler(handler);
        let running = PluginHarness::new()
            .config_override("livecell.forward.max_pending_uploads", json!(1))
            .plugin(livecell)
            .boot_http(Router::new(), None)
            .await
            .unwrap();
        let router = running.http().unwrap();
        Self {
            running,
            router,
            runtime,
            discarded,
            stalled,
            release,
        }
    }

    /// 发出一个会停在 handler 里的上传，等 handler 进入后丢弃请求。
    async fn drop_mid_handler(&self, page: &[String; 3]) {
        let stalled = self
            .router
            .clone()
            .oneshot(Self::request(page, "stall.txt", 3, "abc"));
        tokio::select! {
            response = stalled => panic!("the handler must stay parked: {response:?}"),
            () = self.stalled.notified() => {}
        }
    }

    async fn open(&self) -> [String; 3] {
        let response = self
            .router
            .clone()
            .oneshot(Request::get("/upload").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = axum::body::to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        [
            "data-livecell-page",
            "data-livecell-connection",
            "data-livecell-csrf",
        ]
        .map(|name| {
            let marker = format!("{name}=\"");
            let value = html.split_once(&marker).unwrap().1;
            value.split_once('"').unwrap().0.to_string()
        })
    }

    fn request(
        page: &[String; 3],
        name: &str,
        declared: usize,
        body: &'static str,
    ) -> Request<Body> {
        Request::post("/_livecell/upload")
            .header("x-kxed-page", &page[0])
            .header("x-kxed-connection", &page[1])
            .header("x-kxed-csrf", &page[2])
            .header("x-kxed-revision", "0")
            .header("x-kxed-upload-field", "field%3Afile")
            .header("x-kxed-upload-name", name)
            .header(header::CONTENT_LENGTH, declared.to_string())
            .body(Body::from(body))
            .unwrap()
    }

    async fn upload(&self, name: &str, declared: usize, body: &'static str) -> StatusCode {
        let page = self.open().await;
        let request = Self::request(&page, name, declared, body);
        self.router.clone().oneshot(request).await.unwrap().status()
    }

    async fn shutdown(mut self) {
        self.running.shutdown().await.unwrap();
    }

    async fn discarded_eventually(&self, token: &str) {
        let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
        while !self
            .discarded
            .lock()
            .unwrap()
            .iter()
            .any(|seen| seen == token)
        {
            assert!(
                tokio::time::Instant::now() < deadline,
                "{token} was never discarded"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}

#[tokio::test]
async fn short_bodies_and_handler_failures_return_their_pending_ticket() {
    let uploads = Uploads::boot().await;
    assert_ne!(uploads.upload("short.txt", 3, "ab").await, StatusCode::OK);
    assert_ne!(uploads.upload("broken.txt", 3, "abc").await, StatusCode::OK);
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    assert!(uploads.discarded.lock().unwrap().is_empty());
    uploads.shutdown().await;
}

#[tokio::test]
async fn a_request_dropped_while_the_handler_writes_returns_its_pending_ticket() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    uploads.shutdown().await;
}

/// handler 在请求被丢弃后才写完：它写下的对象仍要交回 on_discard，不能成为无人引用的孤儿。
#[tokio::test]
async fn a_file_written_after_its_request_was_dropped_is_handed_back_for_deletion() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;
    assert!(uploads.discarded.lock().unwrap().is_empty());
    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    let stats = uploads.runtime.metrics_snapshot();
    assert_eq!((stats.upload_handler_ok, stats.upload_discard_ok), (1, 1));
    uploads.shutdown().await;
}

/// 字节预算在读 body 之前判定；请求断开后仍在写入的 handler 继续占着它的字节。
/// 每条上传至少按 min(4096, max_upload_bytes) 计费，申报 3 字节在这里扣 4。
#[tokio::test]
async fn an_upload_beyond_the_in_flight_byte_budget_is_refused_before_its_body_is_read() {
    let uploads = Uploads::boot_with(LivecellLimits {
        max_upload_bytes: 4,
        max_in_flight_upload_bytes: 4,
        ..LivecellLimits::default()
    })
    .await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;
    assert_eq!(uploads.runtime.metrics_snapshot().upload_in_flight_bytes, 4);

    let page = uploads.open().await;
    let refused = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "ok.txt", 3, "abc"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    let snapshot = uploads.runtime.metrics_snapshot();
    assert_eq!(snapshot.upload_budget_reject_total, 1);

    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    while uploads.runtime.metrics_snapshot().upload_in_flight_bytes != 0 {
        assert!(
            tokio::time::Instant::now() < deadline,
            "budget never returned"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    uploads.shutdown().await;
}

/// 上传在途名额加收尾名额超过 plugin task group 的一半时 build 期拒绝，命令不会被上传挤占。
#[tokio::test]
async fn too_many_in_flight_uploads_fail_the_build() {
    let limits = LivecellLimits {
        max_in_flight_uploads: 257,
        ..LivecellLimits::default()
    };
    let livecell = LivecellPlugin::with_limits(limits).unwrap();
    let booted = PluginHarness::new()
        .plugin(livecell)
        .boot_http(Router::new(), None)
        .await;
    let error = format!("{:?}", booted.err().expect("the build must fail closed"));
    assert!(error.contains("max_in_flight_uploads"), "{error}");
}

/// handler 声明存储暂时满载：浏览器得到可重试的 503，不计入 handler 失败。
#[tokio::test]
async fn a_busy_upload_handler_answers_a_retryable_503() {
    let uploads = Uploads::boot().await;
    let page = uploads.open().await;
    let busy = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "busy.txt", 3, "abc"))
        .await
        .unwrap();
    assert_eq!(busy.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(busy.headers().contains_key(header::RETRY_AFTER));
    let stats = uploads.runtime.metrics_snapshot();
    assert_eq!(stats.upload_handler_failed, 0);
    assert_eq!(stats.upload_handler_unavailable, 1);
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    uploads.shutdown().await;
}

/// 存储挂起时卡住的 handler 只占上传自己的在途名额：后续上传回 503，命令照常执行。
#[tokio::test]
async fn a_stalled_upload_handler_leaves_commands_running() {
    let uploads = Uploads::boot_with(LivecellLimits {
        max_in_flight_uploads: 1,
        ..LivecellLimits::default()
    })
    .await;
    let page = uploads.open().await;
    uploads.drop_mid_handler(&page).await;

    let refused = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "ok.txt", 3, "abc"))
        .await
        .unwrap();
    assert_eq!(refused.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(refused.headers().contains_key(header::RETRY_AFTER));
    let snapshot = uploads.runtime.metrics_snapshot();
    assert_eq!(snapshot.upload_budget_reject_total, 1);

    let event = json!({
        "version": PROTOCOL_VERSION, "connection": page[1], "page": page[0], "csrf": page[2],
        "revision": 0, "event_id": "while-stalled", "kind": "event", "target": "save",
        "calls": [{"method": "save"}],
    });
    let command = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(event.to_string()))
        .unwrap();
    let response = uploads.router.clone().oneshot(command).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let snapshot = uploads.runtime.metrics_snapshot();
    assert_eq!(snapshot.command_busy_reject_total, 0);

    uploads.release.notify_one();
    uploads.discarded_eventually("stored/stall.txt").await;
    uploads.shutdown().await;
}

#[tokio::test]
async fn a_file_written_for_a_failed_commit_is_handed_back_for_deletion() {
    let uploads = Uploads::boot().await;
    assert_ne!(uploads.upload("raced.txt", 3, "abc").await, StatusCode::OK);
    uploads.discarded_eventually("stored/raced.txt").await;
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
    assert_eq!(
        *uploads.discarded.lock().unwrap(),
        vec!["stored/raced.txt".to_string()]
    );
    uploads.shutdown().await;
}
