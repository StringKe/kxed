//! 开发态 `.ftl` 文件监听与原子热重载：复用 `kxed_core::fs_watch` 的防抖事件监听与内容指纹扫描，原子替换 `Catalog`。

use kxed_core::fs_watch::{watch_dirs_debounced, DirScanner};
use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_i18n::{load_dir, Catalog};
use notify_fs::{RecursiveMode, Watcher};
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
