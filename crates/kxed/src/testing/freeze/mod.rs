use std::path::{Path, PathBuf};

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
pub(super) use kxed_utils::freeze::stopped;
pub(super) use kxed_utils::freeze::{send, stop_outside_write_lock};

/// `sqlite://` 或 `sqlite:` URL 指向的数据库文件；相对路径按节点工作目录解析，其他存储返回 `None`。
pub(super) fn sqlite_file(url: &str, working_directory: &Path) -> Option<PathBuf> {
    let path = url
        .strip_prefix("sqlite://")
        .or_else(|| url.strip_prefix("sqlite:"))?;
    let path = path.split('?').next().unwrap_or(path);
    if path.is_empty() || path == ":memory:" {
        return None;
    }
    Some(working_directory.join(path))
}
