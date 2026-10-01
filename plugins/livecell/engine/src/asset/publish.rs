//! `assets.publish_dir` 的导出：把当前生效的资产写成 `<hash>/<public path>`，
//! 让 nginx 或 CDN 直接服务，请求不再穿过应用进程。

use super::dir::{ensure_directory, io_error, relative_target, AssetDirError};
use super::{content_hash, AssetSource, Script, Style};
use std::collections::HashSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// 导出结果按 `<hash>/<public path>` 列出，与 `assets.base_url` 拼出的 URL 逐段对应，
/// 运维可以直接拿它核对反向代理的 root。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetPublishReport {
    written: Vec<String>,
}

impl AssetPublishReport {
    pub fn written(&self) -> &[String] {
        &self.written
    }
}

/// 旧 hash 目录不清理：滚动发布期间已经发出去的页面仍然引用旧 URL，
/// 删掉它们会让这些页面在下一次资产请求上直接 404。
pub(super) fn publish(
    styles: &[Style],
    scripts: &[Script],
    dir: &Path,
) -> Result<AssetPublishReport, AssetDirError> {
    ensure_directory(dir)?;
    let mut report = AssetPublishReport::default();
    let mut seen = HashSet::new();
    let sources = styles
        .iter()
        .map(|style| style.source)
        .chain(scripts.iter().map(|script| script.source));
    for source in sources {
        let AssetSource::File {
            logical_path,
            content,
        } = source
        else {
            continue;
        };
        let public_path = source.public_path().unwrap_or(logical_path);
        let Some(relative) = relative_target(public_path) else {
            return Err(AssetDirError::UnsafeLogicalPath {
                logical_path: logical_path.to_string(),
            });
        };
        let hash = format!("{:016x}", content_hash(content));
        let published = format!("{hash}/{public_path}");
        if !seen.insert(published.clone()) {
            continue;
        }
        write_atomic(&dir.join(hash), &relative, content)?;
        report.written.push(published);
    }
    Ok(report)
}

/// 同目录临时文件加 rename 是同一文件系统内的原子替换：N>1 下多个进程写同一份
/// 内容因此幂等，静态服务永远读不到半截文件。
fn write_atomic(root: &Path, relative: &Path, content: &str) -> Result<(), AssetDirError> {
    let target = root.join(relative);
    let parent = target.parent().unwrap_or(root).to_path_buf();
    std::fs::create_dir_all(&parent).map_err(|error| io_error(&parent, &error))?;
    let temp = temp_path(&parent, relative);
    replace_with(&temp, &target, |file| file.write_all(content.as_bytes()))
}

/// rename 前 sync_all：掉电后正式文件名下不会是空文件，CDN 按 immutable 缓存的正是这个名字。
/// 写入失败（ENOSPC）同样删除临时文件，build fail-closed 后反复重启不累积残片。
fn replace_with(
    temp: &Path,
    target: &Path,
    write: impl FnOnce(&mut std::fs::File) -> std::io::Result<()>,
) -> Result<(), AssetDirError> {
    let written = std::fs::File::create(temp).and_then(|mut file| {
        write(&mut file)?;
        file.sync_all()
    });
    if let Err(error) = written {
        let _ = std::fs::remove_file(temp);
        return Err(io_error(temp, &error));
    }
    if let Err(error) = std::fs::rename(temp, target) {
        let _ = std::fs::remove_file(temp);
        return Err(io_error(target, &error));
    }
    Ok(())
}

/// pid 加进程内序号让同机并发导出不会撞同一个临时文件；跨机器各写各自的目录。
fn temp_path(parent: &Path, relative: &Path) -> PathBuf {
    let name = relative
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("asset");
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    parent.join(format!(".{name}.{}.{sequence}.tmp", std::process::id()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kxed-asset-publish-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_failed_write_leaves_neither_a_temp_file_nor_a_target() {
        let dir = scratch("write-failure");
        let temp = dir.join(".app.css.tmp");
        let target = dir.join("app.css");
        let error = replace_with(&temp, &target, |file| {
            std::io::Write::write_all(file, b"body{")?;
            Err(std::io::Error::other("no space left on device"))
        })
        .unwrap_err();
        assert!(matches!(error, AssetDirError::Io { .. }), "{error}");
        assert!(!temp.exists());
        assert!(!target.exists());
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_completed_write_replaces_the_target_with_the_full_content() {
        let dir = scratch("write-complete");
        std::fs::write(dir.join("app.css"), "old").unwrap();
        write_atomic(&dir, Path::new("app.css"), "body{color:red}").unwrap();
        assert_eq!(
            std::fs::read_to_string(dir.join("app.css")).unwrap(),
            "body{color:red}"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
