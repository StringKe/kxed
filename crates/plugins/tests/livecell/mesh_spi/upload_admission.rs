//! forward 开启时上传只在字节预留成功之前占准入名额：挂在慢 handler 里的上传不挤掉命令。

use crate::scripted::{ScriptedMesh, plugin};
use kxed_core::http::body::Body;
use kxed_core::http::{Request, StatusCode, header};
use kxed_core::testing::PluginHarness;
use kxed_plugins::livecell::{
    LivecellForward, MountedPage, PROTOCOL_VERSION, UploadHandler, UploadedFile, Viewer,
};
use serde_json::json;
use std::sync::Arc;
use tokio::sync::{Semaphore, mpsc};

fn upload(page: &MountedPage, name: &str) -> Request<Body> {
    Request::post("/_livecell/upload")
        .header("x-kxed-page", &page.page)
        .header("x-kxed-connection", &page.connection)
        .header("x-kxed-csrf", &page.csrf)
        .header("x-kxed-revision", page.revision.to_string())
        .header("x-kxed-upload-field", "field%3Afile")
        .header("x-kxed-upload-name", name)
        .header(header::CONTENT_LENGTH, "3")
        .body(Body::from("abc"))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uploads_parked_in_a_slow_handler_leave_command_admission_free() {
    let (entered, mut parked) = mpsc::unbounded_channel();
    let gate = Arc::new(Semaphore::new(0));
    let release = gate.clone();
    let handler = UploadHandler::new(move |request| {
        let entered = entered.clone();
        let gate = gate.clone();
        async move {
            let _ = entered.send(());
            if let Ok(permit) = gate.acquire().await {
                permit.forget();
            }
            Ok(UploadedFile {
                token: format!("stored/{}", request.name),
                name: request.name,
                content_type: request.content_type,
                size: request.bytes.len() as u64,
            })
        }
    });
    let livecell = plugin().with_upload_handler(handler);
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .state(ScriptedMesh::clustered().installed())
        .config_override("livecell.forward.max_in_flight", json!(2))
        .plugin(livecell)
        .boot_http(kxed_core::http::Router::new(), None)
        .await
        .expect("boot livecell with http");
    running
        .require_state::<LivecellForward>()
        .expect("the clustered mesh turns forward on");
    let router = running.http().expect("http router");
    let page = runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .expect("mount the probe page");

    let uploads = ["a.txt", "b.txt"].map(|name| {
        let router = router.clone();
        let request = upload(&page, name);
        tokio::spawn(async move { router.call_oneshot(request).await })
    });
    for _ in 0..2 {
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, parked.recv())
            .await
            .expect("both uploads reach the handler")
            .expect("handler channel open");
    }

    let other = runtime
        .mount("/probe", None, Viewer::anonymous())
        .await
        .expect("mount a second page");
    let event = json!({
        "version": PROTOCOL_VERSION, "connection": other.connection, "page": other.page,
        "csrf": other.csrf, "revision": other.revision, "event_id": "while-parked",
        "kind": "event", "target": "save", "calls": [{"method": "save"}],
    });
    let command = Request::post("/_livecell")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(event.to_string()))
        .unwrap();
    let response = router.clone().call_oneshot(command).await;
    assert_ne!(response.status(), StatusCode::SERVICE_UNAVAILABLE);

    release.add_permits(2);
    for upload in uploads {
        let response = upload.await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
    }
    running.shutdown().await.expect("shutdown livecell");
}
