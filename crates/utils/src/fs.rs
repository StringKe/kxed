//! 在受信目录中写入临时文件，完成后原子替换单个文件。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时文件写入并 `sync_all` 后原子 `rename` 覆盖 `path`，失败自动清理临时文件；
/// Unix 下传入 `mode`（如 `Some(0o600)`、`Some(0o644)`、`Some(0o755)`）时同时设置精确权限。
pub fn atomic_write(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    let (mut file, pending) = PendingRename::create(path, mode)?;
    let result = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    result?;
    pending.commit()
}

/// 与临时文件一起创建的提交凭证。调用方负责完成写入、按需同步并关闭文件。
/// 目录应由应用独占管理，提交前不要移动目录或替换临时文件。
#[must_use = "未提交时会尝试删除临时文件"]
pub struct PendingRename {
    temporary: PathBuf,
    target: PathBuf,
    active: bool,
}

impl PendingRename {
    /// 在目标所在目录独占创建文件，Unix 下可指定精确权限。父目录须已存在。
    pub fn create(path: &Path, mode: Option<u32>) -> io::Result<(File, Self)> {
        let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
        let target = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()?.join(path)
        };
        let parent = target.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let (temporary, file) = create_temp_file(parent, &name.to_string_lossy(), mode)?;
        let pending = Self {
            temporary,
            target,
            active: true,
        };
        let pair = (file, pending);
        apply_mode(&pair.0, mode)?;
        Ok(pair)
    }

    /// 以同目录重命名替换目标。失败时保留原错误并尝试删除临时文件。
    pub fn commit(mut self) -> io::Result<()> {
        fs::rename(&self.temporary, &self.target)?;
        self.active = false;
        Ok(())
    }

    /// 放弃替换，返回显式清理的结果。
    pub fn abort(mut self) -> io::Result<()> {
        self.active = false;
        fs::remove_file(&self.temporary)
    }
}

impl Drop for PendingRename {
    fn drop(&mut self) {
        if self.active {
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

fn create_temp_file(
    parent: &Path,
    file_name: &str,
    mode: Option<u32>,
) -> io::Result<(PathBuf, File)> {
    let pid = std::process::id();
    for _ in 0..16 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let candidate = parent.join(format!(".{file_name}.{pid}-{seq}.tmp"));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if let Some(perm) = mode {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(perm);
        }
        #[cfg(not(unix))]
        let _ = mode;
        match options.open(&candidate) {
            Ok(file) => return Ok((candidate, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate temporary file",
    ))
}

#[cfg(unix)]
fn apply_mode(file: &File, mode: Option<u32>) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    if let Some(perm) = mode {
        file.set_permissions(fs::Permissions::from_mode(perm))?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn apply_mode(_file: &File, _mode: Option<u32>) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(label: &str) -> PathBuf {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "kxed-utils-fs-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn atomic_write_creates_overwrites_and_leaves_no_temp_files() {
        let dir = scratch_dir("basic");
        let target = dir.join("config.json");

        atomic_write(&target, b"{\"v\":1}", None).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{\"v\":1}");

        atomic_write(&target, b"{\"v\":2}", None).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{\"v\":2}");

        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["config.json".to_owned()]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replacing_a_file_preserves_existing_hard_links() {
        let dir = scratch_dir("hard-link");
        let target = dir.join("request.json");
        let snapshot = dir.join("snapshot.json");
        fs::write(&target, b"previous").unwrap();
        fs::hard_link(&target, &snapshot).unwrap();

        atomic_write(&target, b"next", None).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"next");
        assert_eq!(fs::read(&snapshot).unwrap(), b"previous");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn abort_and_drop_preserve_other_writers_and_existing_contents() {
        let dir = scratch_dir("parallel");
        let target = dir.join("result");
        fs::write(&target, b"previous").unwrap();
        let (mut file, pending) = PendingRename::create(&target, None).unwrap();
        file.write_all(b"first").unwrap();

        let (other, cancelled) = PendingRename::create(&target, None).unwrap();
        drop(other);
        cancelled.abort().unwrap();
        drop(PendingRename::create(&target, None).unwrap());
        assert_eq!(fs::read(&target).unwrap(), b"previous");
        file.write_all(b"-second").unwrap();
        drop(file);
        pending.commit().unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"first-second");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atomic_write_cleans_up_temp_file_when_rename_fails() {
        let dir = scratch_dir("rename-fail");
        let target_dir = dir.join("already-a-dir");
        fs::create_dir(&target_dir).unwrap();

        let err = atomic_write(&target_dir, b"payload", None).unwrap_err();
        assert!(
            err.kind() != io::ErrorKind::NotFound,
            "unexpected error: {err}"
        );

        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["already-a-dir".to_owned()]);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn atomic_write_fails_on_missing_parent_directory() {
        let dir = scratch_dir("missing-parent");
        let missing = dir.join("no-such-dir").join("out.bin");
        let err = atomic_write(&missing, b"abc", None).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn atomic_write_applies_unix_modes() {
        use std::os::unix::fs::PermissionsExt;

        let dir = scratch_dir("modes");
        for (name, expected_mode) in [
            ("secret.pem", 0o600),
            ("public.pem", 0o644),
            ("script.sh", 0o755),
        ] {
            let path = dir.join(name);
            atomic_write(&path, b"data", Some(expected_mode)).unwrap();
            let actual = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(actual, expected_mode, "mode mismatch for {name}");
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
