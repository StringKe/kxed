//! 同一个 procedure（同一个函数、同一个名字）依次经 Livecell 组件、`/_rpc` HTTP 与 Tauri IPC 三个入口调用。

use crate::support::keychain;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use kxed::plugins::livecell::{
    Html, LiveComponent, LiveProcedures, LiveResult, LivecellPlugin, MountCtx, RenderCtx, Viewer,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{query, ProcedurePlugin};
use kxed_tauri::{Desktop, DesktopOptions};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};
use tower::ServiceExt;

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
pub struct Shout {
    #[garde(length(chars, min = 1, max = 32))]
    word: String,
    #[garde(range(min = 1, max = 3))]
    times: u8,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
pub struct Shouted {
    text: String,
}

#[query(name = "test.shared.shout", public)]
async fn shout(_ctx: &AppCtx, input: Shout) -> Result<Shouted, AppErr> {
    Ok(Shouted {
        text: input.word.to_uppercase().repeat(usize::from(input.times)),
    })
}

/// Livecell 入口：组件在 mount 里按函数的名字调用。
#[derive(Default)]
struct Shouter {
    text: String,
}

impl LiveComponent for Shouter {
    async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
        let answer = ctx
            .call(
                shout,
                Shout {
                    word: "hello".into(),
                    times: 2,
                },
            )
            .await?;
        self.text = answer.text;
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> Html {
        Html::text(&self.text)
    }
}

fn input() -> Value {
    json!({ "word": "hello", "times": 2 })
}

async fn over_http(running: &RunningPluginHarness, name: &str) -> (StatusCode, Value) {
    let request = Request::post(format!("/_rpc/{name}"))
        .header("content-type", "application/json")
        .header("sec-fetch-site", "same-origin")
        .body(Body::from(input().to_string()))
        .unwrap();
    let response = running.http().unwrap().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn ipc_request(url: &str, name: &str) -> InvokeRequest {
    InvokeRequest {
        cmd: "kxed_rpc".into(),
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: url.parse().unwrap(),
        body: tauri::ipc::InvokeBody::Json(
            json!({ "name": name, "input": input(), "callId": "1", "onFrame": null }),
        ),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_owned(),
    }
}

/// 经 `kxed_rpc` 命令本身（mock webview），不是直接调 `Desktop::run`。
async fn over_ipc(desktop: Desktop, name: &'static str) -> Result<Value, Value> {
    let app = kxed_tauri::install_unchecked(mock_builder())
        .build(mock_context(noop_assets()))
        .unwrap();
    app.manage(desktop);
    let main = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .unwrap();
    let url = main.url().unwrap().to_string();
    tokio::task::spawn_blocking(move || {
        get_ipc_response(&main, ipc_request(&url, name))
            .map(|body| body.deserialize::<Value>().unwrap())
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_procedure_answers_through_livecell_rpc_http_and_the_tauri_ipc() {
    let name: &'static str = shout.into();
    let livecell = LivecellPlugin::new()
        .page("/shout", Shouter::default)
        .unwrap();
    let runtime = livecell.runtime();
    let mut running = PluginHarness::new()
        .config_override("livecell.forward.enabled", json!("false"))
        .plugin(livecell)
        .plugin(ProcedurePlugin::new())
        .boot_http(axum::Router::new(), None)
        .await
        .unwrap();
    let expected = json!({ "text": "HELLOHELLO" });

    let mounted = runtime
        .mount("/shout", None, Viewer::anonymous())
        .await
        .unwrap();
    assert!(
        mounted.html.into_string().contains("HELLOHELLO"),
        "the Livecell component rendered the procedure's answer"
    );
    assert_eq!(
        over_http(&running, name).await,
        (StatusCode::OK, expected.clone())
    );

    let desktop = Desktop::new(running.app(), keychain(), DesktopOptions::new()).unwrap();
    assert_eq!(over_ipc(desktop, name).await, Ok(expected));
    running.shutdown().await.unwrap();
}
