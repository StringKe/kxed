//! 共享本地目录/文件指纹扫描与热重载工具。
//! 统一 `templates`、`i18n` 与 `tls` 的变更检测、防抖监听与停机轮询，避免各模块重复造轮子。

use crate::plugin::PluginStopToken;
use parking_lot::Mutex;
use std::collections::HashMap;
#[cfg(feature = "file-watch")]
use std::future::Future;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// 大于常见文件系统的时间戳刻度（含秒级）：之后的改写一定得到更晚的修改时间。
const SETTLE: Duration = Duration::from_secs(2);

/// 跨复查保留每个文件上次读到的内容哈希，元数据未变且已静止的文件跳过正文读取。
#[derive(Default)]
pub struct DirScanner {
    extension: Option<&'static str>,
    seen: Mutex<HashMap<PathBuf, Seen>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    len: u64,
    modified: Option<SystemTime>,
}

#[derive(Clone, Copy)]
struct Seen {
    stamp: Stamp,
    content: u64,
    settled: bool,
}

impl DirScanner {
    /// 扫描目录下全部文件。
    pub fn new() -> Self {
        Self::default()
    }

    /// 仅纳入指定扩展名（不含 `.`，如 `"ftl"`）的文件。
    pub fn with_extension(extension: &'static str) -> Self {
        Self {
            extension: Some(extension),
            seen: Mutex::default(),
        }
    }

    /// 递归计算目录指纹；目录不可读时返回 `None`。
    pub fn fingerprint(&self, dir: &Path) -> Option<u64> {
        let mut seen = self.seen.lock();
        let mut walk = Walk {
            extension: self.extension,
            previous: &seen,
            current: HashMap::new(),
            hasher: DefaultHasher::new(),
        };
        walk.visit(dir).ok()?;
        let fingerprint = walk.hasher.finish();
        *seen = walk.current;
        Some(fingerprint)
    }
}

struct Walk<'a> {
    extension: Option<&'static str>,
    previous: &'a HashMap<PathBuf, Seen>,
    current: HashMap<PathBuf, Seen>,
    hasher: DefaultHasher,
}

impl Walk<'_> {
    fn visit(&mut self, dir: &Path) -> io::Result<()> {
        let mut entries = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                path.hash(&mut self.hasher);
                self.visit(&path)?;
            } else {
                if let Some(ext) = self.extension {
                    if path.extension().is_none_or(|found| found != ext) {
                        continue;
                    }
                }
                path.hash(&mut self.hasher);
                let content = self.content(path);
                content.hash(&mut self.hasher);
            }
        }
        Ok(())
    }

    fn content(&mut self, path: PathBuf) -> u64 {
        let metadata = match std::fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) => return hash_of(error.kind()),
        };
        let stamp = Stamp {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        };
        let seen = match self.previous.get(&path) {
            Some(known) if known.settled && known.stamp == stamp => *known,
            _ => read(&path, stamp),
        };
        self.current.insert(path, seen);
        seen.content
    }
}

fn read(path: &Path, stamp: Stamp) -> Seen {
    let read_at = SystemTime::now();
    let content = match std::fs::read(path) {
        Ok(bytes) => hash_of(bytes),
        Err(error) => hash_of(error.kind()),
    };
    let settled = stamp.modified.is_some_and(|modified| {
        read_at
            .duration_since(modified)
            .is_ok_and(|age| age >= SETTLE)
    });
    Seen {
        stamp,
        content,
        settled,
    }
}

fn hash_of(value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

/// 等待下一个轮询周期；收到停机令牌时返回 `false`，周期到期返回 `true`。适合 k8s Secret 符号链接轮询等场景。
pub async fn wait_interval(interval: Duration, stop: &PluginStopToken) -> bool {
    tokio::select! {
        biased;
        () = stop.cancelled() => false,
        () = tokio::time::sleep(interval) => true,
    }
}

/// 基于 OS 原生文件系统事件的防抖目录监听循环。
/// 调用方通过 `register` 注册监听目录，每次防抖窗口结束后触发 `on_change` 回调。
#[cfg(feature = "file-watch")]
#[cfg_attr(docsrs, doc(cfg(feature = "file-watch")))]
pub async fn watch_dirs_debounced<Stop, State, R, F>(
    debounce: Duration,
    stop: Stop,
    register: R,
    on_change: F,
) -> Result<(), notify_fs::Error>
where
    Stop: Future<Output = ()>,
    State: Send + 'static,
    R: FnOnce(&mut notify_fs::RecommendedWatcher) -> Option<State>,
    F: FnMut(&mut State) + Send + 'static,
{
    use notify_fs::{Event, EventKind};
    use tokio::sync::mpsc;

    let (tx, mut rx) = mpsc::channel::<()>(1);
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
                                target: "kxed::fs_watch",
                                %error,
                                "fs_watch on_change blocking task failed"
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

#[cfg(test)]
mod tests {
    use super::DirScanner;

    #[test]
    fn dir_scanner_detects_same_length_rewrite_and_extension_filter() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let ftl = dir.path().join("app.ftl");
        let txt = dir.path().join("ignore.txt");
        std::fs::write(&ftl, "v1").unwrap();
        std::fs::write(&txt, "a1").unwrap();

        let all = DirScanner::new();
        let only_ftl = DirScanner::with_extension("ftl");

        let f_all_1 = all.fingerprint(dir.path()).unwrap();
        let f_ftl_1 = only_ftl.fingerprint(dir.path()).unwrap();

        // 修改非 .ftl 文件只影响全量扫描，不影响扩展名过滤扫描
        std::fs::write(&txt, "a2").unwrap();
        assert_ne!(all.fingerprint(dir.path()).unwrap(), f_all_1);
        assert_eq!(only_ftl.fingerprint(dir.path()).unwrap(), f_ftl_1);

        // 同长度改写 .ftl 文件立即改变指纹
        std::fs::write(&ftl, "v2").unwrap();
        assert_ne!(only_ftl.fingerprint(dir.path()).unwrap(), f_ftl_1);
    }

    #[test]
    fn absent_dir_returns_none() {
        let dir = tempfile::tempdir().expect("temporary directory");
        assert_eq!(
            DirScanner::new().fingerprint(&dir.path().join("absent")),
            None
        );
    }
}
