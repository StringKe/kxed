//! autoreload 在每次渲染前按目录内容复查变化：macOS 的 FSEvents 在主机负载高时会延迟或丢事件，
//! 修改时间在同一时钟刻度内也可能不变，所以按路径与文件内容算指纹，不依赖文件系统事件与 mtime。

use std::hash::{DefaultHasher, Hash, Hasher};
use std::io;
use std::path::Path;

/// 目录读不出时返回 `None`，调用方不把它当成变化，否则目录被删后每次渲染都重建。
pub(crate) fn of(dir: &Path) -> Option<u64> {
    let mut hasher = DefaultHasher::new();
    visit(dir, &mut hasher).ok()?;
    Some(hasher.finish())
}

fn visit(dir: &Path, hasher: &mut DefaultHasher) -> io::Result<()> {
    let mut entries = std::fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        path.hash(hasher);
        if entry.file_type()?.is_dir() {
            visit(&path, hasher)?;
        } else {
            match std::fs::read(&path) {
                Ok(bytes) => bytes.hash(hasher),
                Err(error) => error.kind().hash(hasher),
            }
        }
    }
    Ok(())
}
