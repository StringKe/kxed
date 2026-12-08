//! `assets.publish_dir` 的导出：把当前生效的资产写成 `<hash>/<public path>`，让 nginx 或 CDN 直接服务，请求不经过应用进程。

use super::dir::{ensure_directory, io_error, relative_target, AssetDirError};
use super::{content_hash, AssetSource, Script, Style};
use std::collections::HashSet;
use std::path::Path;

/// 导出结果按 `<hash>/<public path>` 列出，与 `assets.base_url` 拼出的 URL 逐段对应，运维可以直接拿它核对反向代理的 root。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetPublishReport {
    written: Vec<String>,
}

impl AssetPublishReport {
    pub fn written(&self) -> &[String] {
        &self.written
    }
}

/// 其他 hash 目录不清理：滚动发布期间已发出的页面仍引用各自 hash 的 URL，删掉它们会让这些页面在下一次资产请求上直接 404。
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

/// 同目录临时文件加 rename 是同一文件系统内的原子替换：N>1 下多个进程写同一份内容因此幂等，静态服务永远读不到半截文件。
fn write_atomic(root: &Path, relative: &Path, content: &str) -> Result<(), AssetDirError> {
    let target = root.join(relative);
    let parent = target.parent().unwrap_or(root);
    std::fs::create_dir_all(parent).map_err(|error| io_error(parent, &error))?;
    kxed_utils::fs::atomic_write(&target, content.as_bytes(), None)
        .map_err(|error| io_error(&target, &error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn scratch(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("kxed-asset-publish-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file() {
        let dir = scratch("write-failure");
        std::fs::create_dir(dir.join("app.css")).unwrap();
        let error = write_atomic(&dir, Path::new("app.css"), "body{").unwrap_err();
        assert!(matches!(error, AssetDirError::Io { .. }), "{error}");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec!["app.css".to_owned()]);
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
