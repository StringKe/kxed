//! 只注册这三个命令。来源窗口在命令内再核对一次 label 与 origin，ACL 之外多一道防线。

use crate::desktop::{Desktop, Source};
use serde_json::Value;
use tauri::ipc::{Channel, JavaScriptChannelId};
use tauri::{Manager, Runtime, State, Webview};

/// `tauri://localhost` 不是 WHATWG 特殊 scheme，`Url::origin` 会给出不透明的 `null`，所以按 scheme、host、port 自己拼。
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

/// 注册内置 IPC 命令及页面重载、关窗时的流取消钩子。`Desktop` 在 `setup` 中嵌入 kxed 启动后经 [`crate::start_embedded`] 交由 Tauri 托管。
/// 业务调用统一走 procedure，应用无需额外设置 `invoke_handler`。安装前先按 `context` 中的 capability 执行 ACL 自检（[`crate::check_acl`]）：
/// 若内置命令未严格限定给 `main_label` 窗口则直接返回错误，阻止命令向全部窗口暴露。
pub fn install<R: Runtime>(
    builder: tauri::Builder<R>,
    context: &mut tauri::Context<R>,
    main_label: &str,
) -> Result<tauri::Builder<R>, String> {
    crate::check_acl(context, main_label)?;
    Ok(install_unchecked(builder))
}

/// 页面加载事件处理入口（独立成函数供不触发 `on_page_load` 的 mock runtime 测试直接调用）。
/// `Finished` 到达时新页面脚本可能已发出调用，因此仅在 `Started` 阶段取消前序页面的流与值调用。
#[doc(hidden)]
pub fn page_load(desktop: &Desktop, label: &str, event: tauri::webview::PageLoadEvent) {
    if event == tauri::webview::PageLoadEvent::Started {
        desktop.cancel_webview(label);
    }
}

/// 不做 ACL 自检的装配，只给 mock runtime 的测试用：mock context 没有 capability，过不了自检。
#[doc(hidden)]
pub fn install_unchecked<R: Runtime>(builder: tauri::Builder<R>) -> tauri::Builder<R> {
    builder
        .invoke_handler(tauri::generate_handler![
            kxed_rpc,
            kxed_rpc_cancel,
            kxed_rpc_ack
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
