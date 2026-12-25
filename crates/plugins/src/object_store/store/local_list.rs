//! 本机目录的有序列举：按 key 字典序深度优先遍历，读够一页即停，整个排在 `after` 之前的子目录不进入。
//! 目录名按「名字加 `/`」参与排序，`a/x` 因此排在 `a.txt` 与 `a-b` 之后、`a0` 之前，与整串 key 的字典序一致。

use super::{ObjectPage, ObjectStoreClient, ObjectStoreError};
use object_store::ObjectMeta;
use object_store::path::Path;
use std::cmp::Ordering;
use std::io::ErrorKind;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{self, AtomicBool};
use walkdir::{DirEntry, WalkDir};

/// 本页的调用方放弃等待结果（超时或被取消）时置位，blocking 线程上的遍历据此提前退出，释放 blocking 池线程。
struct Abandon(Arc<AtomicBool>);

impl Drop for Abandon {
    fn drop(&mut self) {
        self.0.store(true, atomic::Ordering::Relaxed);
    }
}

impl ObjectStoreClient {
    pub(super) async fn list_local(
        &self,
        root: PathBuf,
        prefix: Option<&Path>,
        after: Option<&Path>,
        limit: usize,
    ) -> Result<ObjectPage, ObjectStoreError> {
        let start = resolve_start(&root, prefix).map_err(ObjectStoreError::Store)?;
        let after = after.cloned();
        let found = self
            .abandonable(move |stop| first_objects(&root, &start, after.as_ref(), limit + 1, stop))
            .await?;
        // 遍历到条目与读元数据之间被删的对象不出现在页里，`next` 仍按遍历到的 key 给，下一页不漏。
        let next = found
            .get(limit)
            .and(found.get(limit - 1))
            .map(|(key, _)| key.clone());
        let objects = found
            .into_iter()
            .take(limit)
            .filter_map(|(_, meta)| meta)
            .collect();
        Ok(ObjectPage { objects, next })
    }

    /// `walk` 在 blocking 线程上运行，整体受一次 `timeout` 约束；调用方超时或被取消时 `stop` 置位。
    async fn abandonable<T: Send + 'static>(
        &self,
        walk: impl FnOnce(&AtomicBool) -> object_store::Result<T> + Send + 'static,
    ) -> Result<T, ObjectStoreError> {
        let abandon = Abandon(Arc::new(AtomicBool::new(false)));
        let stop = Arc::clone(&abandon.0);
        self.bounded(async move { tokio::task::spawn_blocking(move || walk(&stop)).await? })
            .await
    }
}

/// `start` 下排在 `after` 之后的前 `wanted` 个对象与它们的元数据，元数据在遍历时就地读取；不存在的前缀与遍历途中消失的条目按空处理，与 `LocalFileSystem::list` 相同。`stop` 置位后立即终止遍历。
fn first_objects(
    root: &std::path::Path,
    start: &std::path::Path,
    after: Option<&Path>,
    wanted: usize,
    stop: &AtomicBool,
) -> object_store::Result<Vec<(Path, Option<ObjectMeta>)>> {
    let mut found = Vec::new();
    let mut entries = WalkDir::new(start)
        .min_depth(1)
        .follow_links(true)
        .sort_by(key_order)
        .into_iter();
    while let Some(entry) = entries.next() {
        if stop.load(atomic::Ordering::Relaxed) {
            return Err(generic("the listing was abandoned"));
        }
        let entry = match entry {
            Ok(entry) => entry,
            Err(error)
                if error.io_error().map(std::io::Error::kind) == Some(ErrorKind::NotFound) =>
            {
                continue;
            }
            Err(error) => return Err(generic(error)),
        };
        let key = key_of(root, entry.path())?;
        if entry.file_type().is_dir() {
            if after.is_some_and(|after| passed(&key, after)) {
                entries.skip_current_dir();
            }
            continue;
        }
        if !entry.file_type().is_file()
            || !is_object_name(&key)
            || after.is_some_and(|after| key <= *after)
        {
            continue;
        }
        let meta = object_meta(&entry, &key)?;
        found.push((key, meta));
        if found.len() == wanted {
            break;
        }
    }
    Ok(found)
}

/// 与 `LocalFileSystem::head` 同一份元数据：`follow_links` 下 `metadata()` 跟随符号链接，ETag 按 object_store 的 inode、修改时间（微秒）与大小拼成，`list` 与 `head` 给出的 ETag 因此一致。条目已被删时返回 `None`。
fn object_meta(entry: &DirEntry, key: &Path) -> object_store::Result<Option<ObjectMeta>> {
    let metadata = match entry.metadata() {
        Ok(metadata) => metadata,
        Err(error) if error.io_error().map(std::io::Error::kind) == Some(ErrorKind::NotFound) => {
            return Ok(None);
        }
        Err(error) => return Err(generic(error)),
    };
    let modified = metadata.modified().map_err(generic)?;
    let micros = kxed_utils::time::system_time_to_unix_micros(modified)
        .ok()
        .and_then(|value| u64::try_from(value).ok())
        .unwrap_or(0);
    #[cfg(unix)]
    let inode = std::os::unix::fs::MetadataExt::ino(&metadata);
    // object_store 的 `LocalFileSystem` 在非 Unix 上同样记 0，`list` 与 `head` 的 ETag 仍一致。
    #[cfg(not(unix))]
    let inode = 0_u64;
    let size = metadata.len();
    Ok(Some(ObjectMeta {
        location: key.clone(),
        last_modified: modified.into(),
        size,
        e_tag: Some(format!("\"{inode:x}-{micros:x}-{size:x}\"")),
        version: None,
    }))
}

fn key_order(left: &DirEntry, right: &DirEntry) -> Ordering {
    sort_name(left).cmp(sort_name(right))
}

fn sort_name(entry: &DirEntry) -> impl Iterator<Item = &u8> {
    let tail: &'static [u8] = if entry.file_type().is_dir() {
        b"/"
    } else {
        b""
    };
    entry.file_name().as_encoded_bytes().iter().chain(tail)
}

/// 目录 `directory` 下的 key 都以 `directory/` 开头，`after` 排在这个前缀之后又不以它开头时，它们都不大于 `after`。
fn passed(directory: &Path, after: &Path) -> bool {
    let inside = format!("{directory}/");
    let after = after.as_ref();
    after > inside.as_str() && !after.starts_with(&inside)
}

/// 本机目录分片上传的暂存文件名以 `#` 加数字结尾，`LocalFileSystem::list` 同样跳过它们。
fn is_object_name(key: &Path) -> bool {
    match key.filename().and_then(|name| name.split_once('#')) {
        Some((_, suffix)) if !suffix.is_empty() => {
            !suffix.bytes().all(|byte| byte.is_ascii_digit())
        }
        _ => true,
    }
}

fn resolve_start(root: &std::path::Path, prefix: Option<&Path>) -> object_store::Result<PathBuf> {
    let Some(prefix) = prefix else {
        return Ok(root.to_path_buf());
    };
    let mut dir = root.to_path_buf();
    for part in prefix.parts() {
        dir.push(clean_segment(part.as_ref())?);
    }
    Ok(dir)
}

fn clean_segment(segment: &str) -> object_store::Result<&str> {
    if segment.is_empty() || matches!(segment, "." | "..") || segment.contains(['/', '\\', ':']) {
        return Err(generic(format!("invalid object path segment {segment:?}")));
    }
    let mut components = std::path::Path::new(segment).components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(_)), None) => Ok(segment),
        _ => Err(generic(format!("invalid object path segment {segment:?}"))),
    }
}

fn key_of(root: &std::path::Path, path: &std::path::Path) -> object_store::Result<Path> {
    let relative = path.strip_prefix(root).map_err(generic)?;
    let mut parts = Vec::new();
    for part in relative.iter() {
        let part = part
            .to_str()
            .ok_or_else(|| generic(format!("non-UTF-8 name under {}", root.display())))?;
        parts.push(clean_segment(part)?);
    }
    Ok(Path::parse(parts.join("/"))?)
}

fn generic(
    error: impl Into<Box<dyn std::error::Error + Send + Sync + 'static>>,
) -> object_store::Error {
    object_store::Error::Generic {
        store: "LocalFileSystem",
        source: error.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 调用方已放弃的列举在下一个条目处停下，不读完目录。
    #[test]
    fn an_abandoned_listing_stops_walking() {
        let root = tempfile::tempdir().unwrap();
        std::fs::write(root.path().join("a.txt"), "a").unwrap();
        let walk =
            |stop: bool| first_objects(root.path(), root.path(), None, 10, &AtomicBool::new(stop));
        assert_eq!(walk(false).unwrap().len(), 1);
        assert!(walk(true).is_err());
    }

    /// 列举超时后调用方立即得到 `TimedOut`，blocking 线程上的遍历随后看到置位并退出，释放 blocking 池线程。
    #[tokio::test]
    async fn a_timed_out_listing_stops_its_walk() {
        let root = tempfile::tempdir().unwrap();
        let stores = ObjectStoreClient::local(root.path())
            .unwrap()
            .with_timeout(std::time::Duration::from_millis(50));
        let (stopped, observed) = std::sync::mpsc::channel();
        let outcome = stores
            .abandonable(move |stop| {
                while !stop.load(atomic::Ordering::Relaxed) {
                    std::thread::sleep(std::time::Duration::from_millis(1));
                }
                stopped.send(()).unwrap();
                Ok(())
            })
            .await;
        assert!(
            matches!(outcome, Err(ObjectStoreError::TimedOut)),
            "{outcome:?}"
        );
        observed
            .recv_timeout(kxed_core::testing::EVENT_LIMIT)
            .expect("the walk must stop once the listing timed out");
    }

    #[test]
    fn path_normalization_rejects_backslashes_and_colons() {
        let root = tempfile::tempdir().unwrap();
        for bad in ["a\\b", "..\\outside", "C:", "drive:file", "foo:bar"] {
            let parsed = Path::parse(bad).unwrap();
            assert!(resolve_start(root.path(), Some(&parsed)).is_err(), "{bad}");
            assert!(clean_segment(bad).is_err(), "{bad}");
        }
        assert!(resolve_start(root.path(), Some(&Path::from("safe/sub"))).is_ok());
    }
}
