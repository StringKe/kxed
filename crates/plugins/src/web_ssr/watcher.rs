use crate::web_ssr::http::WebSsrState;
use kxed_core::plugin::{PluginError, PluginResult};
use notify_fs::{EventKind, RecommendedWatcher, RecursiveMode, Watcher, recommended_watcher};
use std::path::Path;
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

pub(crate) struct DevWatcherHandle {
    pub _watcher: RecommendedWatcher,
    pub stop_tx: oneshot::Sender<()>,
}

pub(crate) fn start_hot_reload_watcher(
    dir: &Path,
    state: &Arc<WebSsrState>,
) -> Result<DevWatcherHandle, PluginError> {
    let server_dir = dir.join("server");
    let web_index = dir.join("web").join("index.html");
    let (tx, mut rx) = mpsc::channel::<()>(8);
    let mut watcher = recommended_watcher(move |res: Result<notify_fs::Event, _>| {
        if let Ok(event) = res {
            if matches!(
                event.kind,
                EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
            ) {
                let _ = tx.try_send(());
            }
        }
    })
    .map_err(|err| PluginError::message(format!("web_ssr watcher init failed: {err}")))?;

    watcher
        .watch(&server_dir, RecursiveMode::NonRecursive)
        .map_err(|err| PluginError::message(format!("web_ssr watch server/ failed: {err}")))?;
    if web_index.exists() {
        let _ = watcher.watch(&web_index, RecursiveMode::NonRecursive);
    }

    let (stop_tx, mut stop_rx) = oneshot::channel();
    let dir_owned = dir.to_path_buf();
    let state_owned = Arc::clone(state);
    tokio::spawn(async move {
        loop {
            tokio::select! {
                _ = &mut stop_rx => break,
                msg = rx.recv() => {
                    if msg.is_none() {
                        break;
                    }
                    while rx.try_recv().is_ok() {}
                    let ssr_path = dir_owned.join("server").join("ssr.js");
                    if let Ok(new_source) = tokio::fs::read_to_string(&ssr_path).await {
                        if !new_source.trim().is_empty() {
                            if let Err(err) = state_owned.runtime.reload(new_source).await {
                                tracing::warn!(
                                    target: "kxed::web_ssr",
                                    error = %err,
                                    "dev hot reload failed, keeping previous bundle"
                                );
                            } else {
                                if let Ok(idx) = tokio::fs::read_to_string(dir_owned.join("web").join("index.html")).await {
                                    *state_owned.index_html.write() = idx;
                                }
                                tracing::info!(
                                    target: "kxed::web_ssr",
                                    "reloaded server/ssr.js into QuickJS worker pool"
                                );
                            }
                        }
                    }
                }
            }
        }
    });

    let _: fn(Result<_, PluginError>) -> PluginResult = |r| r;
    Ok(DevWatcherHandle {
        _watcher: watcher,
        stop_tx,
    })
}
