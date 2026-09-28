use crate::LivecellPlugin;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{
    ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent, RenderContext,
    UploadHandler, UploadedFile,
};
use serde_json::json;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tower::ServiceExt;

struct Plain;

impl LiveComponent for Plain {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _: RenderContext<'_>) -> Html {
        Html::text("plain")
    }
}

/// 票据上限设为 1：任何一条没有归还票据的失败路径都会让下一次上传被拒。
struct Uploads {
    running: RunningPluginHarness,
    router: Router,
    discarded: Arc<Mutex<Vec<String>>>,
    stalled: Arc<Notify>,
}

impl Uploads {
    async fn boot() -> Self {
        let discarded: Arc<Mutex<Vec<String>>> = Arc::default();
        let stalled = Arc::new(Notify::new());
        let livecell = LivecellPlugin::new();
        let runtime = livecell.runtime();
        runtime.page("/upload", || Plain).unwrap();
        let racer = runtime.clone();
        let entered = stalled.clone();
        let sink = discarded.clone();
        let handler = UploadHandler::new(move |request| {
            let racer = racer.clone();
            let entered = entered.clone();
            async move {
                match request.name.as_str() {
                    "broken.txt" => return Err("disk full".to_string()),
                    "stall.txt" => {
                        entered.notify_one();
                        std::future::pending::<()>().await;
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
        runtime.upload_handler(handler);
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
            discarded,
            stalled,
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
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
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
    let stalled = uploads
        .router
        .clone()
        .oneshot(Uploads::request(&page, "stall.txt", 3, "abc"));
    tokio::select! {
        response = stalled => panic!("the handler must stay parked: {response:?}"),
        () = uploads.stalled.notified() => {}
    }
    assert_eq!(uploads.upload("ok.txt", 3, "abc").await, StatusCode::OK);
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
