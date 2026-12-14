//! 进程级装配：桌面单实例保护收拢进 `#[cfg(desktop)]`，tracing 初始化全平台可用。

#[cfg(desktop)]
use tauri::plugin::TauriPlugin;
#[cfg(desktop)]
use tauri::{Manager, Runtime};
use tracing_subscriber::EnvFilter;

#[cfg(desktop)]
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
