//! 本机目录的有序列举：按 key 字典序深度优先遍历，读够一页即停，整个排在 `after` 之前的子目录不进入。
//! 目录名按「名字加 `/`」参与排序，`a/x` 因此排在 `a.txt` 与 `a-b` 之后、`a0` 之前，与整串 key 的字典序一致。

use super::{ObjectPage, ObjectStoreError, ObjectStores};
use object_store::path::Path;
use object_store::ObjectStoreExt;
use std::cmp::Ordering;
use std::io::ErrorKind;
use std::path::PathBuf;
use walkdir::{DirEntry, WalkDir};

impl ObjectStores {
    pub(super) async fn list_local(
        &self,
        root: PathBuf,
        prefix: Option<&Path>,
        after: Option<&Path>,
        limit: usize,
    ) -> Result<ObjectPage, ObjectStoreError> {
        let start = prefix.map_or_else(
            || root.clone(),
            |prefix| {
                prefix.parts().fold(root.clone(), |directory, part| {
                    directory.join(part.as_ref())
                })
            },
        );
        let after = after.cloned();
        let store = self.store.clone();
        self.bounded(async move {
            let keys = tokio::task::spawn_blocking(move || {
                first_keys(&root, &start, after.as_ref(), limit + 1)
            })
            .await??;
            // 取完路径到读元数据之间被删的对象不出现在页里，`next` 仍按遍历到的 key 给，下一页不漏。
            let next = keys.get(limit).and(keys.get(limit - 1)).cloned();
            let mut objects = Vec::with_capacity(keys.len().min(limit));
            for key in keys.iter().take(limit) {
                match store.head(key).await {
                    Ok(meta) => objects.push(meta),
                    Err(object_store::Error::NotFound { .. }) => {}
                    Err(error) => return Err(error),
                }
            }
            Ok(ObjectPage { objects, next })
        })
        .await
    }
}

/// `start` 下排在 `after` 之后的前 `wanted` 个对象 key；不存在的前缀与遍历途中消失的条目按空处理，与 `LocalFileSystem::list` 相同。
fn first_keys(
    root: &std::path::Path,
    start: &std::path::Path,
    after: Option<&Path>,
    wanted: usize,
) -> object_store::Result<Vec<Path>> {
    let mut keys = Vec::new();
    let mut entries = WalkDir::new(start)
        .min_depth(1)
        .follow_links(true)
        .sort_by(key_order)
        .into_iter();
    while let Some(entry) = entries.next() {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error)
                if error.io_error().map(std::io::Error::kind) == Some(ErrorKind::NotFound) =>
            {
                continue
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
        keys.push(key);
        if keys.len() == wanted {
            break;
        }
    }
    Ok(keys)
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

fn key_of(root: &std::path::Path, path: &std::path::Path) -> object_store::Result<Path> {
    let relative = path.strip_prefix(root).map_err(generic)?;
    let mut parts = Vec::new();
    for part in relative.iter() {
        let part = part
            .to_str()
            .ok_or_else(|| generic(format!("non-UTF-8 name under {}", root.display())))?;
        parts.push(part);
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
