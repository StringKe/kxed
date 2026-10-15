//! autoreload 由后台线程按 `RECHECK` 间隔复查模板目录：macOS 的 FSEvents 在主机负载高时会延迟或丢事件，所以不依赖文件系统事件。
//! 指纹只由路径与内容决定；同一时间戳刻度内的改写长度与修改时间可能都不变，所以读内容时文件刚改过不到
//! `SETTLE`，这份内容就不沿用，下次复查再读，直到某次读取时它已经静止 `SETTLE` 以上，之后只比对元数据。

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime};

/// 大于常见文件系统的时间戳刻度（含秒级）：之后的改写一定得到更晚的修改时间。
const SETTLE: Duration = Duration::from_secs(2);

/// 保存模板到下一次渲染看到改动的最长间隔，也是遍历目录的频率上限。
pub(crate) const RECHECK: Duration = Duration::from_millis(250);

/// 遍历与 stat 在专用线程上做，渲染路径只读最近一次指纹：不占 tokio worker，也不在 reloader 的锁里。
pub(crate) struct Watch {
    dir: PathBuf,
    scanner: Scanner,
    latest: AtomicU64,
    stopped: Mutex<bool>,
    wake: Condvar,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Watch {
    /// 线程在 [`Watch::stop`] 或 `Templates` 释放后退出：应用持有的句柄活得比 plugin 久时，停机照样结束线程。
    pub(crate) fn start(dir: PathBuf) -> io::Result<Arc<Self>> {
        let scanner = Scanner::default();
        let initial = scanner.fingerprint(&dir).unwrap_or_default();
        let watch = Arc::new(Self {
            dir,
            scanner,
            latest: AtomicU64::new(initial),
            stopped: Mutex::new(false),
            wake: Condvar::new(),
            thread: Mutex::new(None),
        });
        let weak = Arc::downgrade(&watch);
        let thread = std::thread::Builder::new()
            .name("kxed-templates-watch".to_owned())
            .spawn(move || poll(&weak))?;
        *watch.thread.lock().unwrap_or_else(PoisonError::into_inner) = Some(thread);
        Ok(watch)
    }

    pub(crate) fn current(&self) -> u64 {
        self.latest.load(Ordering::Acquire)
    }

    /// 返回时线程已结束；指纹停在最后一次复查的值。
    pub(crate) fn stop(&self) {
        *self.stopped.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.wake.notify_all();
        let thread = self
            .thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(thread) = thread {
            if thread.join().is_err() {
                tracing::error!("the templates watch thread panicked");
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn thread_finished(&self) -> bool {
        self.thread
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_none_or(JoinHandle::is_finished)
    }

    fn wait_for_stop(&self) -> bool {
        let stopped = self.stopped.lock().unwrap_or_else(PoisonError::into_inner);
        let (stopped, _) = self
            .wake
            .wait_timeout_while(stopped, RECHECK, |stopped| !*stopped)
            .unwrap_or_else(PoisonError::into_inner);
        *stopped
    }
}

/// 目录读不出时保留上一次的指纹，否则目录被删后每次渲染都重建。
fn poll(watch: &Weak<Watch>) {
    while let Some(watch) = watch.upgrade() {
        if watch.wait_for_stop() {
            return;
        }
        if let Some(now) = watch.scanner.fingerprint(&watch.dir) {
            watch.latest.store(now, Ordering::Release);
        }
    }
}

/// 跨复查保留每个文件上次读到的内容哈希，元数据没变且已静止的文件不再读内容。
#[derive(Default)]
pub(crate) struct Scanner {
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

impl Scanner {
    pub(crate) fn fingerprint(&self, dir: &Path) -> Option<u64> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let mut walk = Walk {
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
            path.hash(&mut self.hasher);
            if entry.file_type()?.is_dir() {
                self.visit(&path)?;
            } else {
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

#[cfg(test)]
mod tests {
    use super::{Scanner, Watch, RECHECK};
    use kxed_core::testing::EVENT_LIMIT;

    /// 没有渲染时后台线程照样复查，改动在若干个间隔内反映到指纹上。
    #[test]
    fn the_watch_thread_sees_an_edit_without_a_render() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let page = dir.path().join("page.html");
        std::fs::write(&page, "v1").unwrap();
        let watch = Watch::start(dir.path().to_path_buf()).expect("watch thread");
        let before = watch.current();
        std::fs::write(&page, "v2 longer").unwrap();
        let started = std::time::Instant::now();
        while watch.current() == before {
            assert!(started.elapsed() < EVENT_LIMIT, "the edit was not seen");
            std::thread::sleep(RECHECK);
        }
    }

    /// 句柄仍被持有时，stop 也让线程结束；守护上限 `EVENT_LIMIT`。
    #[test]
    fn stop_ends_the_thread_while_the_handle_is_still_held() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let watch = Watch::start(dir.path().to_path_buf()).expect("watch thread");
        assert!(!watch.thread_finished(), "the thread runs after start");
        let (done, stopped) = std::sync::mpsc::channel();
        let stopping = watch.clone();
        std::thread::spawn(move || {
            stopping.stop();
            done.send(()).expect("the test is waiting");
        });
        stopped
            .recv_timeout(EVENT_LIMIT)
            .expect("stop returns within EVENT_LIMIT");
        assert!(watch.thread_finished());
    }

    /// 紧接着的同长度改写可能落在同一时间戳刻度内，元数据不变时仍要看出内容变了。
    #[test]
    fn a_same_length_rewrite_right_after_a_scan_changes_the_fingerprint() {
        let dir = tempfile::tempdir().expect("temporary directory");
        let page = dir.path().join("page.html");
        std::fs::write(&page, "v1").unwrap();
        let scanner = Scanner::default();
        let first = scanner.fingerprint(dir.path()).expect("readable directory");
        assert_eq!(scanner.fingerprint(dir.path()), Some(first), "unchanged");

        std::fs::write(&page, "v2").unwrap();
        let second = scanner.fingerprint(dir.path()).expect("readable directory");
        assert_ne!(second, first);
        std::fs::write(dir.path().join("added.html"), "").unwrap();
        assert_ne!(
            scanner.fingerprint(dir.path()),
            Some(second),
            "a new file counts"
        );
    }

    #[test]
    fn an_unreadable_directory_has_no_fingerprint() {
        let dir = tempfile::tempdir().expect("temporary directory");
        assert_eq!(
            Scanner::default().fingerprint(&dir.path().join("absent")),
            None
        );
    }
}
