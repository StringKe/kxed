//! 开发态 `.ftl` 文件监听与原子热重载：复用 `kxed_core::fs_watch::DirScanner` 的内容指纹扫描与 OS 原生事件防抖监听，原子替换 `Catalog`。

use kxed_core::fs_watch::DirScanner;
use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_i18n::{load_dir, Catalog};
use notify_fs::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

const DEBOUNCE: Duration = Duration::from_millis(120);

pub(crate) struct WatchTarget {
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    pub(crate) catalog: Arc<Catalog>,
    pub(crate) bundles: Vec<(String, String)>,
}

struct TrackedCatalog {
    target: WatchTarget,
    scanner: DirScanner,
    fingerprint: Option<u64>,
}

/// 监听全部词库目录的 `.ftl` 变更，防抖后原子替换对应 `Catalog`；语法错误时仅打 warn 并保留上一份有效词库。
pub(crate) async fn watch_catalogs(
    targets: Vec<WatchTarget>,
    stop: PluginStopToken,
) -> PluginResult {
    watch_catalogs_until(targets, stop.cancelled()).await
}

async fn watch_catalogs_until(
    targets: Vec<WatchTarget>,
    stop: impl Future<Output = ()>,
) -> PluginResult {
    if targets.is_empty() {
        return Ok(());
    }

    if let Err(error) = watch_dirs_debounced(
        DEBOUNCE,
        stop,
        |watcher| {
            let mut tracked: Vec<TrackedCatalog> = Vec::with_capacity(targets.len());
            for target in targets {
                if let Err(error) = watcher.watch(&target.dir, RecursiveMode::Recursive) {
                    tracing::warn!(
                        target: "kxed::i18n",
                        catalog = %target.name,
                        dir = %target.dir.display(),
                        %error,
                        "failed to watch Fluent catalog directory"
                    );
                    continue;
                }
                let scanner = DirScanner::with_extension("ftl");
                let fingerprint = scanner.fingerprint(&target.dir);
                tracked.push(TrackedCatalog {
                    target,
                    scanner,
                    fingerprint,
                });
            }
            (!tracked.is_empty()).then_some(tracked)
        },
        |tracked| reload_changed(tracked),
    )
    .await
    {
        tracing::warn!(target: "kxed::i18n", %error, "failed to initialize Fluent auto-reload watcher");
    }
    Ok(())
}

/// 基于 OS 原生文件系统事件的防抖目录监听循环。
async fn watch_dirs_debounced<Stop, State, R, F>(
    debounce: Duration,
    stop: Stop,
    register: R,
    on_change: F,
) -> Result<(), notify_fs::Error>
where
    Stop: Future<Output = ()>,
    State: Send + 'static,
    R: FnOnce(&mut RecommendedWatcher) -> Option<State>,
    F: FnMut(&mut State) + Send + 'static,
{
    let (tx, mut rx) = tokio::sync::mpsc::channel::<()>(1);
    let mut watcher = notify_fs::recommended_watcher(move |event: Result<Event, _>| {
        if let Ok(event) = event {
            if !matches!(event.kind, EventKind::Access(_)) {
                let _ = tx.try_send(());
            }
        }
    })?;

    let Some(state) = register(&mut watcher) else {
        return Ok(());
    };
    let mut state_and_cb = Some((state, on_change));

    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            received = rx.recv() => {
                if received.is_none() {
                    break;
                }
                tokio::select! {
                    () = &mut stop => break,
                    () = tokio::time::sleep(debounce) => {}
                }
                while rx.try_recv().is_ok() {}
                if let Some((mut current_state, mut cb)) = state_and_cb.take() {
                    match tokio::task::spawn_blocking(move || {
                        cb(&mut current_state);
                        (current_state, cb)
                    })
                    .await
                    {
                        Ok(returned) => state_and_cb = Some(returned),
                        Err(error) => {
                            tracing::error!(
                                target: "kxed::i18n",
                                %error,
                                "i18n auto-reload blocking task failed"
                            );
                            break;
                        }
                    }
                }
            }
        }
    }
    drop(watcher);
    Ok(())
}

fn reload_changed(tracked: &mut [TrackedCatalog]) {
    for entry in tracked {
        let current = entry.scanner.fingerprint(&entry.target.dir);
        if current == entry.fingerprint {
            continue;
        }
        entry.fingerprint = current;
        let target = &entry.target;
        match load_dir(&target.dir) {
            Ok(builder) => {
                let overlaid = target.bundles.iter().try_fold(builder, |b, (locale, ftl)| {
                    b.add_ftl(locale, ftl)
                        .map_err(|error| (locale.as_str(), error))
                });
                let builder = match overlaid {
                    Ok(builder) => builder,
                    Err((locale, error)) => {
                        tracing::warn!(
                            target: "kxed::i18n",
                            catalog = %target.name,
                            dir = %target.dir.display(),
                            locale,
                            %error,
                            "failed to overlay declarative Fluent bundle during reload; keeping previous catalog"
                        );
                        continue;
                    }
                };
                let reloaded = builder.build();
                if reloaded.is_empty() {
                    tracing::warn!(
                        target: "kxed::i18n",
                        catalog = %target.name,
                        dir = %target.dir.display(),
                        "reloaded Fluent catalog is empty; keeping previous catalog"
                    );
                    continue;
                }
                target.catalog.replace_from(reloaded);
                tracing::info!(
                    target: "kxed::i18n",
                    catalog = %target.name,
                    dir = %target.dir.display(),
                    "reloaded Fluent catalog"
                );
            }
            Err(error) => {
                tracing::warn!(
                    target: "kxed::i18n",
                    catalog = %target.name,
                    dir = %target.dir.display(),
                    %error,
                    "failed to reload Fluent catalog; keeping previous catalog"
                );
            }
        }
    }
}

#[cfg(test)]
#[path = "reload_tests.rs"]
mod reload_tests;
