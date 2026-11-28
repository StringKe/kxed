//! 进程级装配：单实例与日志。进程内同时只能有一个嵌入 kxed（`APP_SLOT`），重复启动靠系统层单实例挡住。

use tauri::plugin::TauriPlugin;
use tauri::{Manager, Runtime};
use tracing_subscriber::EnvFilter;

/// 重复启动时跳过创建新实例，将焦点交还已运行的 `main_label` 窗口（最小化或隐藏时先恢复）。
/// 必须是第一个注册的 plugin：`builder.plugin(kxed_tauri::single_instance("main"))`。
pub fn single_instance<R: Runtime>(main_label: &str) -> TauriPlugin<R> {
    let label = main_label.to_owned();
    tauri_plugin_single_instance::init(move |app, _args, _cwd| {
        let Some(window) = app.get_webview_window(&label) else {
            return;
        };
        if let Err(error) = window
            .unminimize()
            .and_then(|()| window.show())
            .and_then(|()| window.set_focus())
        {
            tracing::warn!(%error, "the running window could not take focus for the second launch");
        }
    })
}

/// 安装进程级 tracing subscriber：`App::start` 不装日志。`RUST_LOG` 优先，没有时用 `default_filter`（如 `"info"`）；
/// 已经装过时保持原样，所以测试与重复调用安全。
pub fn init_tracing(default_filter: &str) {
    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));
    if tracing_subscriber::fmt()
        .with_env_filter(filter)
        .try_init()
        .is_err()
    {
        tracing::debug!("a tracing subscriber is already installed");
    }
}
