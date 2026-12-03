//! 开发态 `.ftl` 文件监听与原子热重载：基于 OS 原生 `notify` 事件驱动（零轮询），防抖后调用 `load_dir` 原子替换 `Catalog`。

use kxed_core::plugin::{PluginResult, PluginStopToken};
use kxed_i18n::{load_dir, Catalog};
use notify_fs::{Event, EventKind, RecursiveMode, Watcher};
use std::fs;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tokio::sync::mpsc;

const DEBOUNCE: Duration = Duration::from_millis(120);

pub(crate) struct WatchTarget {
    pub(crate) name: String,
    pub(crate) dir: PathBuf,
    pub(crate) catalog: Arc<Catalog>,
}

type Fingerprint = Vec<(PathBuf, Option<SystemTime>, u64)>;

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

    let (tx, mut rx) = mpsc::unbounded_channel::<()>();
    let mut watcher = match notify_fs::recommended_watcher(move |event: Result<Event, _>| {
        if let Ok(event) = event {
            if !matches!(event.kind, EventKind::Access(_)) {
                let _ = tx.send(());
            }
        }
    }) {
        Ok(watcher) => watcher,
        Err(error) => {
            tracing::warn!(target: "kxed::i18n", %error, "failed to initialize Fluent auto-reload watcher");
            return Ok(());
        }
    };

    let mut tracked: Vec<(WatchTarget, Fingerprint)> = Vec::with_capacity(targets.len());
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
        let fingerprint = dir_fingerprint(&target.dir);
        tracked.push((target, fingerprint));
    }

    if tracked.is_empty() {
        return Ok(());
    }

    tokio::pin!(stop);
    loop {
        tokio::select! {
            () = &mut stop => break,
            received = rx.recv() => {
                if received.is_none() {
                    break;
                }
                // 防抖：吸收编辑器保存（写临时文件 + rename）产生的一连串事件。
                tokio::select! {
                    () = &mut stop => break,
                    () = tokio::time::sleep(DEBOUNCE) => {}
                }
                while rx.try_recv().is_ok() {}
                reload_changed(&mut tracked);
            }
        }
    }
    drop(watcher);
    Ok(())
}

fn reload_changed(tracked: &mut [(WatchTarget, Fingerprint)]) {
    for (target, previous) in tracked {
        let current = dir_fingerprint(&target.dir);
        if current == *previous {
            continue;
        }
        *previous = current;
        match load_dir(&target.dir) {
            Ok(builder) => {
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

fn dir_fingerprint(dir: &Path) -> Fingerprint {
    let mut entries = Vec::new();
    let Ok(locales) = fs::read_dir(dir) else {
        return entries;
    };
    for locale_entry in locales.flatten() {
        let locale_path = locale_entry.path();
        if !locale_path.is_dir() {
            continue;
        }
        let Ok(files) = fs::read_dir(&locale_path) else {
            continue;
        };
        for file_entry in files.flatten() {
            let path = file_entry.path();
            if path.extension().is_none_or(|ext| ext != "ftl") || !path.is_file() {
                continue;
            }
            if let Ok(meta) = fs::metadata(&path) {
                entries.push((path, meta.modified().ok(), meta.len()));
            }
        }
    }
    entries.sort_by(|a, b| a.0.cmp(&b.0));
    entries
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_i18n::Locale;
    use std::time::Instant;

    fn write_ftl(root: &Path, rel: &str, content: &str) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, content).expect("write");
    }

    async fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if predicate() {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
        predicate()
    }

    #[tokio::test]
    async fn watcher_reloads_valid_ftl_and_preserves_previous_catalog_on_syntax_error() {
        let dir = tempfile::tempdir().expect("tempdir");
        write_ftl(dir.path(), "en/main.ftl", "greeting = Hello v1\n");
        let catalog = Arc::new(load_dir(dir.path()).expect("initial").build());

        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(watch_catalogs_until(
            vec![WatchTarget {
                name: "default".to_owned(),
                dir: dir.path().to_path_buf(),
                catalog: Arc::clone(&catalog),
            }],
            async move {
                let _ = stop_rx.await;
            },
        ));

        // 稍作等待让 OS watcher 完成注册。
        tokio::time::sleep(Duration::from_millis(100)).await;

        // 1. 合法修改：原子热重载生效。
        write_ftl(dir.path(), "en/main.ftl", "greeting = Hello v2!\n");
        assert!(
            wait_until(Duration::from_secs(3), || {
                catalog.message(&Locale::en(), "greeting") == "Hello v2!"
            })
            .await,
            "catalog should reload to v2"
        );

        // 2. 写入语法错误：保留上一份有效词库（v2），进程不崩溃。
        write_ftl(dir.path(), "en/main.ftl", "broken line without equals\n");
        tokio::time::sleep(Duration::from_millis(350)).await;
        assert_eq!(catalog.message(&Locale::en(), "greeting"), "Hello v2!");

        // 3. 修复语法后继续热重载生效（v3）。
        write_ftl(dir.path(), "en/main.ftl", "greeting = Hello v3!!\n");
        assert!(
            wait_until(Duration::from_secs(3), || {
                catalog.message(&Locale::en(), "greeting") == "Hello v3!!"
            })
            .await,
            "catalog should recover to v3"
        );

        let _ = stop_tx.send(());
        task.await.expect("watcher exited cleanly").expect("ok");
    }

    #[tokio::test]
    async fn watcher_reloads_site_catalog_independently() {
        let global_dir = tempfile::tempdir().expect("global");
        let site_dir = tempfile::tempdir().expect("site");
        write_ftl(global_dir.path(), "en/main.ftl", "title = Global\n");
        write_ftl(site_dir.path(), "en/site.ftl", "banner = Site v1\n");

        let global_catalog = Arc::new(load_dir(global_dir.path()).expect("global").build());
        let site_catalog = Arc::new(load_dir(site_dir.path()).expect("site").build());

        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task = tokio::spawn(watch_catalogs_until(
            vec![
                WatchTarget {
                    name: "default".to_owned(),
                    dir: global_dir.path().to_path_buf(),
                    catalog: Arc::clone(&global_catalog),
                },
                WatchTarget {
                    name: "blog".to_owned(),
                    dir: site_dir.path().to_path_buf(),
                    catalog: Arc::clone(&site_catalog),
                },
            ],
            async move {
                let _ = stop_rx.await;
            },
        ));

        tokio::time::sleep(Duration::from_millis(100)).await;
        write_ftl(site_dir.path(), "en/site.ftl", "banner = Site v2!\n");
        assert!(
            wait_until(Duration::from_secs(3), || {
                site_catalog.message(&Locale::en(), "banner") == "Site v2!"
            })
            .await,
            "site catalog should reload independently"
        );
        assert_eq!(global_catalog.message(&Locale::en(), "title"), "Global");

        let _ = stop_tx.send(());
        task.await.expect("watcher exited cleanly").expect("ok");
    }
}
