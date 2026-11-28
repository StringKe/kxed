use kxed_core::plugin::{PluginError, PluginResult};
use std::path::{Path, PathBuf};

/// 命令进程按自己的工作目录解析相对路径的 SQLite；文件不存在时 SQLite 会建出一份空库，命令在空库上报成功或缺表，所以在连接之前拒绝。
pub(crate) fn refuse_missing_relative_file(url: &str, working_dir: &Path) -> PluginResult {
    match missing_relative_file(url, working_dir) {
        Some(file) => Err(PluginError::message(format!(
            "database file {} does not exist: database.url is a SQLite path relative to the working directory, and a command does not create an empty database; run it in the service's working directory or set an absolute path",
            file.display()
        ))),
        None => Ok(()),
    }
}

fn missing_relative_file(url: &str, working_dir: &Path) -> Option<PathBuf> {
    if super::memory::is_sqlite_memory(url) {
        return None;
    }
    let rest = url.strip_prefix("sqlite:")?;
    let rest = rest.strip_prefix("//").unwrap_or(rest);
    let path = rest.split_once('?').map_or(rest, |(path, _)| path);
    if path.is_empty() || path.starts_with('/') {
        return None;
    }
    let file = working_dir.join(path);
    (!file.exists()).then_some(file)
}

#[cfg(test)]
mod tests {
    use super::missing_relative_file;

    #[test]
    fn only_a_missing_relative_file_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("present.sqlite"), b"").unwrap();
        let missing = missing_relative_file("sqlite://absent.sqlite?mode=rwc", dir.path());
        assert_eq!(missing, Some(dir.path().join("absent.sqlite")));
        for url in [
            "sqlite://present.sqlite?mode=rwc",
            "sqlite:///tmp/absent.sqlite",
            "sqlite::memory:",
            "sqlite://file.sqlite?mode=memory",
            "postgres://localhost/app",
        ] {
            assert_eq!(missing_relative_file(url, dir.path()), None, "{url}");
        }
    }
}
