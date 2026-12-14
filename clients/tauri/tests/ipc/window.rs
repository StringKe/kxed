//! 来源核对：只有主窗口里的打包前端能调用；其他窗口、sd loopback 页面与远程页面一律 403，ACL 不完整时启动自检失败。

use crate::support::{code, desktop, keychain, Local};
use kxed_tauri::{check_acl, Source};
use serde_json::{json, Value};
use tauri::test::{get_ipc_response, mock_builder, mock_context, noop_assets, INVOKE_KEY};
use tauri::webview::InvokeRequest;
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

async fn from(desktop: &kxed_tauri::Desktop, label: &str, origin: &str) -> Result<Value, Value> {
    desktop
        .run(
            &Source { label, origin },
            "test.local.ping",
            Value::Null,
            "probe",
            None,
            None::<fn(Value) -> bool>,
        )
        .await
}

#[tokio::test]
async fn only_the_main_window_with_the_bundled_origin_is_admitted() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    assert_eq!(
        from(&desktop, "main", "tauri://localhost").await,
        Ok(json!("pong"))
    );
    assert_eq!(
        from(&desktop, "main", "http://tauri.localhost").await,
        Ok(json!("pong"))
    );
    for (label, origin) in [
        ("settings", "tauri://localhost"),
        ("main", "http://127.0.0.1:41023"),
        ("main", "https://evil.example"),
    ] {
        let refused = from(&desktop, label, origin).await.unwrap_err();
        assert_eq!(code(&refused), (403, "forbidden"), "{label} at {origin}");
    }
    near.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_name_outside_the_procedure_charset_is_a_404() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let source = Source {
        label: "main",
        origin: "tauri://localhost",
    };
    for name in ["../admin", "test.local.ping?x=1", "Test.Local.Ping", ""] {
        let refused = desktop
            .run(
                &source,
                name,
                Value::Null,
                "probe",
                None,
                None::<fn(Value) -> bool>,
            )
            .await
            .unwrap_err();
        assert_eq!(code(&refused), (404, "not_found"), "{name}");
    }
    near.shutdown().await.unwrap();
}

fn request(url: &str) -> InvokeRequest {
    InvokeRequest {
        cmd: "kxed_rpc".into(),
        callback: tauri::ipc::CallbackFn(0),
        error: tauri::ipc::CallbackFn(1),
        url: url.parse().unwrap(),
        body: tauri::ipc::InvokeBody::Json(
            json!({ "name": "test.local.ping", "input": null, "callId": "1", "onFrame": null }),
        ),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_ipc_command_checks_the_calling_webview() {
    let mut near = Local::only().boot().await;
    let desktop = desktop(&near, &keychain());
    let app = kxed_tauri::install_unchecked(mock_builder())
        .build(mock_context(noop_assets()))
        .unwrap();
    app.manage(desktop);
    let main = WebviewWindowBuilder::new(&app, "main", WebviewUrl::default())
        .build()
        .unwrap();
    let other = WebviewWindowBuilder::new(&app, "other", WebviewUrl::default())
        .build()
        .unwrap();
    let url = main.url().unwrap().to_string();
    let answered = tokio::task::spawn_blocking(move || {
        let from_main =
            get_ipc_response(&main, request(&url)).map(|body| body.deserialize::<Value>().unwrap());
        let from_other = get_ipc_response(&other, request(&url));
        (from_main, from_other)
    })
    .await
    .unwrap();
    assert_eq!(answered.0, Ok(json!("pong")));
    assert_eq!(code(&answered.1.unwrap_err()), (403, "forbidden"));
    near.shutdown().await.unwrap();
}

#[test]
fn the_embedded_port_is_reused_while_free_and_replaced_once_taken() {
    let dir = std::env::temp_dir().join(format!("kxed-tauri-port-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let first = kxed_tauri::stable_port(&dir).unwrap();
    assert_eq!(kxed_tauri::stable_port(&dir).unwrap(), first);
    let holder = std::net::TcpListener::bind(("127.0.0.1", first)).unwrap();
    let moved = kxed_tauri::stable_port(&dir).unwrap();
    assert_ne!(moved, first);
    drop(holder);
    assert_eq!(
        kxed_tauri::stable_port(&dir).unwrap(),
        moved,
        "the new port is the one remembered"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[derive(serde::Deserialize)]
struct CookieProbe {
    secure: bool,
}

/// 按 Session 与 Livecell 的 section 形状读回缺省，不登记进 binary，所以不与真实 section 争 namespace。
#[derive(serde::Deserialize)]
struct SessionProbe {
    cookie: CookieProbe,
}

#[derive(serde::Deserialize)]
struct LivecellProbe {
    session_cookie: CookieProbe,
}

impl kxed_core::ConfigSection for SessionProbe {
    const NAMESPACE: &'static str = "session";
    fn defaults() -> serde_json::Value {
        serde_json::json!({ "cookie": { "secure": true } })
    }
}

impl kxed_core::ConfigSection for LivecellProbe {
    const NAMESPACE: &'static str = "livecell";
    fn defaults() -> serde_json::Value {
        serde_json::json!({ "session_cookie": { "secure": true } })
    }
}

#[test]
fn the_desktop_profile_turns_off_secure_cookies_and_keeps_tasks_in_the_data_dir() {
    let dir = std::env::temp_dir().join("kxed-tauri-profile");
    let config = kxed_tauri::desktop_config(&dir).unwrap().load().unwrap();
    assert!(!config.config::<SessionProbe>().unwrap().cookie.secure);
    assert!(
        !config
            .config::<LivecellProbe>()
            .unwrap()
            .session_cookie
            .secure
    );
    for namespace in ["session", "livecell"] {
        assert!(
            !config.contains(namespace).unwrap(),
            "an app without the {namespace} plugin must not see the {namespace} section as written"
        );
    }
    let tasks: String = config.get("tasks.storage.url").unwrap();
    assert!(
        tasks.starts_with("sqlite://") && tasks.contains("kxed-tauri-profile"),
        "{tasks}"
    );
}

#[test]
fn the_acl_self_check_rejects_a_missing_or_open_grant() {
    let mut context = mock_context::<tauri::test::MockRuntime, _>(noop_assets());
    let refused = kxed_tauri::install(mock_builder(), &mut context, "main")
        .err()
        .expect("install runs the self-check");
    assert!(refused.contains("is not granted"), "{refused}");
    let missing = check_acl(&mut context, "main").unwrap_err();
    assert!(
        missing.contains("is not granted to the `main` window"),
        "{missing}"
    );
    for command in kxed_tauri::COMMANDS {
        context.runtime_authority_mut().__allow_command(
            command.to_owned(),
            tauri::utils::acl::ExecutionContext::Local,
        );
    }
    let open = check_acl(&mut context, "main").unwrap_err();
    assert!(
        open.contains("is granted beyond the `main` window"),
        "{open}"
    );
}
