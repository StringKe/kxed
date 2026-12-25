mod import;
mod limits;
mod tickets;

use crate::livecell::LivecellPlugin;
use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_livecell::{
    ComponentEvent, EventCtx, LiveComponent, LiveError, LivecellLimits, LivecellRuntime, RenderCtx,
    RenderSsr, UploadHandler, UploadedFile,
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

    fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
        kxed_livecell::store::rendered::import_upload("field:body");
        "plain"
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
