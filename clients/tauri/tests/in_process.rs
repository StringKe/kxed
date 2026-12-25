//! 纯进程内 RPC 模式测试（独立二进制，避免与 `ipc/embedded` 争抢进程级 `APP_SLOT` 与环境变量）。

use axum::Router;
use axum::extract::Request;
use axum::middleware::Next;
use kxed::App;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use kxed_runtime::procedure::{ProcedurePlugin, mutation, query};
use kxed_tauri::{DesktopOptions, Keychain, SnapshotPlugin, Source, start_in_process};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::Manager;
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};

#[derive(Debug, Serialize, Deserialize, garde::Validate, utoipa::ToSchema)]
struct Login {
    #[garde(length(chars, min = 1, max = 32))]
    subject: String,
}

#[derive(Debug, Serialize, Deserialize, utoipa::ToSchema)]
struct Signed {
    token: String,
    subject: String,
}

#[mutation(name = "inproc.login", public)]
async fn login(_ctx: &AppCtx, input: Login) -> Result<Signed, AppErr> {
    Ok(Signed {
        token: input.subject.clone(),
        subject: input.subject,
    })
}

#[mutation(name = "inproc.logout")]
async fn logout(ctx: &AppCtx) -> Result<(), AppErr> {
    ctx.require_identity().await?;
    Ok(())
}

#[query(name = "inproc.local.whoami")]
async fn local_whoami(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx.require_identity().await?.subject().to_owned())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(unsafe_code)]
async fn pure_rpc_in_process_does_not_require_loopback_or_open_page() {
    let guard = GuardName::new("user").unwrap();
    let mut running = PluginHarness::new()
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let state = running.app_state();
    let g = guard.clone();
    let http = running.http().unwrap().layer(axum::middleware::from_fn(
        move |mut request: Request, next: Next| {
            let state = state.clone();
            let g = g.clone();
            async move {
                if let Some(sub) = request
                    .headers()
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.strip_prefix("Bearer "))
                {
                    let ctx = RequestContext::new("remote", state);
                    ctx.set_identity(Arc::new(Identity::new(g, sub, "session").unwrap()))
                        .unwrap();
                    request.extensions_mut().insert(ctx);
                }
                let describe = request.uri().path() == "/_rpc/_describe";
                let response = next.run(request).await;
                if describe {
                    let (parts, body) = response.into_parts();
                    let bytes = axum::body::to_bytes(body, usize::MAX).await.unwrap();
                    let mut doc: Value = serde_json::from_slice(&bytes).unwrap();
                    if let Some(arr) = doc["procedures"].as_array_mut() {
                        arr.retain(|e| {
                            !e["name"]
                                .as_str()
                                .unwrap_or_default()
                                .starts_with("inproc.local.")
                        });
                    }
                    let mut resp = axum::response::Response::from_parts(
                        parts,
                        axum::body::Body::from(serde_json::to_vec(&doc).unwrap()),
                    );
                    resp.headers_mut().remove("content-length");
                    resp
                } else {
                    response
                }
            }
        },
    ));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, http).await.unwrap() });

    // SAFETY: 独立测试二进制内仅本用例读写这两个 KXED__RPC__* 环境变量。
    unsafe {
        std::env::set_var("KXED__RPC__REMOTE", &address);
        std::env::set_var("KXED__RPC__LOCAL", "inproc.local.");
    }
    let mut context = mock_context::<MockRuntime, _>(noop_assets());
    context.config_mut().identifier = format!("dev.kxed.test.inproc.{}", std::process::id());
    let app = mock_builder().build(context).unwrap();
    let handle = app.handle().clone();
    let dir = handle.path().app_local_data_dir().unwrap();
    let kc = Keychain::with_store(keyring_core::mock::Store::new().unwrap(), "dev.kxed.inproc");
    let snapshot = SnapshotPlugin::new().trust_guard(guard);
    let kxed = App::new().plugin(snapshot);

    let desktop = start_in_process(
        kxed,
        &handle,
        kc,
        DesktopOptions::new()
            .login("inproc.login")
            .logout("inproc.logout"),
    )
    .await
    .unwrap();
    assert!(
        handle
            .state::<kxed_tauri::Embedded>()
            .loopback_url()
            .is_none()
    );

    let main = Source {
        label: "main",
        origin: "tauri://localhost",
    };
    desktop
        .run(
            &main,
            "inproc.login",
            json!({ "subject": "bob" }),
            "1",
            None,
            None::<fn(Value) -> bool>,
        )
        .await
        .unwrap();
    let who = desktop
        .run(
            &main,
            "inproc.local.whoami",
            Value::Null,
            "2",
            None,
            None::<fn(Value) -> bool>,
        )
        .await;
    assert_eq!(who, Ok(json!("bob")));

    #[cfg(desktop)]
    assert!(kxed_tauri::open_page(&handle, "sd").is_err());

    drop(desktop);
    drop(handle);
    drop(app);
    // SAFETY: 实例已 drop，仅清理本用例独占的两个环境变量。
    unsafe {
        std::env::remove_var("KXED__RPC__REMOTE");
        std::env::remove_var("KXED__RPC__LOCAL");
    }
    let _ = std::fs::remove_dir_all(&dir);
    running.shutdown().await.unwrap();
}
