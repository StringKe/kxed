//! 文件系统安全原语：同目录临时文件 + `sync_all` + 原子 `rename` 写入。

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 同目录唯一临时文件写入并 `sync_all` 后原子 `rename` 覆盖 `path`，失败自动清理临时文件；
/// Unix 下传入 `mode`（如 `Some(0o600)`、`Some(0o644)`、`Some(0o755)`）时同时设置精确权限。
pub fn atomic_write(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    let parent = match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .map(|name| name.to_string_lossy())
        .unwrap_or_else(|| "file".into());
    let (temp_path, mut file) = create_temp_file(parent, &file_name, mode)?;
    let result = (|| -> io::Result<()> {
        apply_mode(&file, mode)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    drop(file);
    if let Err(error) = result.and_then(|()| fs::rename(&temp_path, path)) {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    Ok(())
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
