//! Tauri IPC 命令入口：主壳 RPC、流取消/背压确认、OTA 健康确认与子应用独立 `kxed_sub_rpc`。

use crate::subapp::TauriSubAppState;
use crate::{Desktop, Source};
use kxed_client_core::ota::OtaManager;
use kxed_client_core::rejection;
use kxed_core::AppErr;
use serde_json::{Value, json};
use std::sync::Arc;
use tauri::ipc::{Channel, JavaScriptChannelId};
use tauri::{Manager, Runtime, State, Webview};

fn origin<R: Runtime>(webview: &Webview<R>) -> String {
    let Ok(url) = webview.url() else {
        return String::new();
    };
    match (url.host_str(), url.port()) {
        (Some(host), Some(port)) => format!("{}://{host}:{port}", url.scheme()),
        (Some(host), None) => format!("{}://{host}", url.scheme()),
        (None, _) => String::new(),
    }
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn kxed_rpc<R: Runtime>(
    webview: Webview<R>,
    desktop: State<'_, Desktop>,
    name: String,
    input: Value,
    call_id: String,
    idempotency_key: Option<String>,
    confirmation: Option<String>,
    on_frame: Option<JavaScriptChannelId>,
) -> Result<Value, Value> {
    let origin = origin(&webview);
    let source = Source {
        label: webview.label(),
        origin: &origin,
    };
    let sink = on_frame.map(|id| {
        let channel: Channel<Value> = id.channel_on(webview.clone());
        move |frame: Value| channel.send(frame).is_ok()
    });
    desktop
        .run_confirmed(
            &source,
            &name,
            input,
            &call_id,
            idempotency_key.as_deref(),
            confirmation.as_deref(),
            sink,
        )
        .await
}

#[tauri::command]
pub fn kxed_rpc_cancel<R: Runtime>(
    webview: Webview<R>,
    desktop: State<'_, Desktop>,
    call_id: String,
) {
    desktop.cancel(webview.label(), &call_id);
}

#[tauri::command]
pub fn kxed_rpc_ack<R: Runtime>(
    webview: Webview<R>,
    desktop: State<'_, Desktop>,
    call_id: String,
    n: u32,
) {
    desktop.ack(webview.label(), &call_id, n);
}

#[tauri::command]
pub fn kxed_ota_notify_ready<R: Runtime>(
    webview: Webview<R>,
    desktop: State<'_, Desktop>,
) -> Result<Value, Value> {
    let origin = origin(&webview);
    let source = Source {
        label: webview.label(),
        origin: &origin,
    };
    desktop.admit(&source).map_err(rejection)?;
    if let Some(ota) = webview.try_state::<Arc<OtaManager>>() {
        ota.notify_ready()
            .map_err(|err| rejection(AppErr::internal(err.to_string())))?;
    }
    Ok(json!({ "ok": true }))
}

#[tauri::command]
pub fn kxed_ota_status<R: Runtime>(
    webview: Webview<R>,
    desktop: State<'_, Desktop>,
) -> Result<Value, Value> {
    let origin = origin(&webview);
    let source = Source {
        label: webview.label(),
        origin: &origin,
    };
    desktop.admit(&source).map_err(rejection)?;
    let Some(ota) = webview.try_state::<Arc<OtaManager>>() else {
        return Ok(json!({ "enabled": false }));
    };
    let state = ota.state();
    Ok(json!({
        "enabled": true,
        "status": ota.status(),
        "activeSlot": state.active_slot,
        "pendingSlot": state.pending_slot,
        "lastRevocationSeq": state.verified_revocation_seq,
    }))
}

#[tauri::command]
pub async fn kxed_sub_rpc<R: Runtime>(
    webview: Webview<R>,
    subapps: State<'_, TauriSubAppState>,
    app_id: String,
    name: String,
    input: Value,
) -> Result<Value, Value> {
    subapps
        .call_from_webview(webview.label(), &app_id, &name, input)
        .await
        .map_err(rejection)
}

pub fn install<R: Runtime>(
    builder: tauri::Builder<R>,
    context: &mut tauri::Context<R>,
    main_label: &str,
) -> Result<tauri::Builder<R>, String> {
    crate::check_acl(context, main_label)?;
    Ok(install_unchecked(builder))
}

#[doc(hidden)]
pub fn page_load(desktop: &Desktop, label: &str, event: tauri::webview::PageLoadEvent) {
    if event == tauri::webview::PageLoadEvent::Started {
        desktop.cancel_webview(label);
    }
}

#[doc(hidden)]
pub fn install_unchecked<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .invoke_handler(tauri::generate_handler![
            kxed_rpc,
            kxed_rpc_cancel,
            kxed_rpc_ack,
            kxed_ota_notify_ready,
            kxed_ota_status,
            kxed_sub_rpc
        ])
        .on_page_load(|webview, payload| {
            if let Some(desktop) = webview.try_state::<Desktop>() {
                page_load(&desktop, webview.label(), payload.event());
            }
        })
        .on_window_event(|window, event| {
            if let (tauri::WindowEvent::Destroyed, Some(desktop)) =
                (event, window.try_state::<Desktop>())
            {
                desktop.cancel_webview(window.label());
                if let Some(pages) = desktop.pages() {
                    pages.revoke(window.label());
                }
            }
        })
}
