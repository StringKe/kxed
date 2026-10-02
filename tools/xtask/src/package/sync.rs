use anyhow::{bail, Context, Result};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::Path;

/// 让 `destination` 与 `source` 内容一致：相同的文件不动以保留 mtime，变更与新增的文件重写，多余的删除。
/// 顶层的 `generated` 名字由调用方维护，既不复制也不删除。
pub(super) fn sync_directory(source: &Path, destination: &Path, generated: &[&str]) -> Result<()> {
    std::fs::create_dir_all(destination)
        .with_context(|| format!("could not create {}", destination.display()))?;
    let mut expected = BTreeSet::new();
    for entry in
        std::fs::read_dir(source).with_context(|| format!("could not read {}", source.display()))?
    {
        let entry = entry?;
        let name = entry.file_name();
        if generated.iter().any(|item| name == *item) {
            continue;
        }
        let kind = entry.file_type()?;
        let target = destination.join(&name);
        if kind.is_dir() {
            if target.is_file() || target.is_symlink() {
                std::fs::remove_file(&target)?;
            }
            sync_directory(&entry.path(), &target, &[])?;
        } else if kind.is_file() {
            write_if_changed(&target, &std::fs::read(entry.path())?)?;
        } else {
            bail!(
                "{} is neither a file nor a directory",
                entry.path().display()
            );
        }
        expected.insert(name);
    }
    remove_unexpected(destination, &expected, generated)
}

/// 新写入的文件取当前 mtime，cargo 才会把它判为已变更；tarball 与 `fs::copy` 带来的旧 mtime 会让它沿用旧产物。
pub(super) fn write_if_changed(path: &Path, content: &[u8]) -> Result<()> {
    if path.is_dir() && !path.is_symlink() {
        std::fs::remove_dir_all(path)?;
    } else if std::fs::read(path).is_ok_and(|current| current == content) {
        return Ok(());
    }
    std::fs::write(path, content).with_context(|| format!("could not write {}", path.display()))
}

fn remove_unexpected(
    destination: &Path,
    expected: &BTreeSet<OsString>,
    generated: &[&str],
) -> Result<()> {
    for entry in std::fs::read_dir(destination)? {
        let entry = entry?;
        let name = entry.file_name();
        if expected.contains(&name) || generated.iter().any(|item| name == *item) {
            continue;
        }
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        }
        .with_context(|| format!("could not remove {}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::sync_directory;
    use std::time::{Duration, SystemTime};

    #[test]
    fn sync_keeps_unchanged_files_rewrites_changed_ones_and_removes_extras() {
        let source = tempfile::tempdir().unwrap();
        let destination = tempfile::tempdir().unwrap();
        std::fs::create_dir(source.path().join("src")).unwrap();
        std::fs::write(source.path().join("src/same.rs"), "same").unwrap();
        std::fs::write(source.path().join("src/changed.rs"), "new").unwrap();
        std::fs::create_dir(destination.path().join("src")).unwrap();
        std::fs::write(destination.path().join("src/same.rs"), "same").unwrap();
        std::fs::write(destination.path().join("src/changed.rs"), "old").unwrap();
        std::fs::write(destination.path().join("src/stale.rs"), "stale").unwrap();
        std::fs::write(destination.path().join("Cargo.lock"), "lock").unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        for file in ["src/same.rs", "src/changed.rs"] {
            let handle = std::fs::File::options()
                .write(true)
                .open(destination.path().join(file))
                .unwrap();
            handle.set_modified(old).unwrap();
        }

        sync_directory(source.path(), destination.path(), &["Cargo.lock"]).unwrap();

        let modified = |file: &str| {
            std::fs::metadata(destination.path().join(file))
                .unwrap()
                .modified()
                .unwrap()
        };
        assert_eq!(modified("src/same.rs"), old);
        assert!(modified("src/changed.rs") > old);
        assert_eq!(
            std::fs::read_to_string(destination.path().join("src/changed.rs")).unwrap(),
            "new"
        );
        assert!(!destination.path().join("src/stale.rs").exists());
        assert!(destination.path().join("Cargo.lock").is_file());
    }
}
