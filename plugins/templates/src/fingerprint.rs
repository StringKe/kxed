//! autoreload 在每次渲染前复查模板目录：macOS 的 FSEvents 在主机负载高时会延迟或丢事件，所以不依赖文件系统事件。
//! 指纹只由路径与内容决定；同一时间戳刻度内的改写长度与修改时间可能都不变，所以读内容时文件刚改过不到
//! `SETTLE`，这份内容就不沿用，下次复查再读，直到某次读取时它已经静止 `SETTLE` 以上，之后只比对元数据。

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime};

/// 大于常见文件系统的时间戳刻度（含秒级）：之后的改写一定得到更晚的修改时间。
const SETTLE: Duration = Duration::from_secs(2);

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
    /// 目录读不出时返回 `None`，调用方不把它当成变化，否则目录被删后每次渲染都重建。
    pub(crate) fn fingerprint(&self, dir: &Path) -> Option<u64> {
        let mut seen = self.seen.lock().unwrap_or_else(PoisonError::into_inner);
        let mut walk = Walk {
            previous: &*seen,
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
    use super::Scanner;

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
