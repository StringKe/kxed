//! `assets.local_dir` 的解析：进程启动时按已注册资产的 logical path 在磁盘上找
//! 同名文件，命中就用磁盘那一份，运维因此不必重新编译 binary 就能替换主题。
//! 请求路径永远不参与拼接；各进程只读自己机器上的目录，内容必须全集群一致。

use super::dir::{ensure_directory, io_error, relative_target, AssetDirError};
use super::{AssetSource, Script, Style};
use std::path::Path;

/// 解析结果既是启动日志的素材，也是测试断言的入口：命中数为 0 时运维能立刻
/// 看出目录放错了位置，而不是等浏览器拿到旧内容才发现。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AssetOverrideReport {
    scanned: usize,
    overridden: Vec<String>,
}

impl AssetOverrideReport {
    /// 参与匹配的 File 资产条数，Inline 与 Remote 不计入。
    pub fn scanned(&self) -> usize {
        self.scanned
    }

    /// 被磁盘那一份取代的资产 public path，顺序与注册顺序一致。
    pub fn overridden(&self) -> &[String] {
        &self.overridden
    }
}

pub(super) fn apply(
    styles: &mut [Style],
    scripts: &mut [Script],
    dir: &Path,
) -> Result<AssetOverrideReport, AssetDirError> {
    ensure_directory(dir)?;
    let mut report = AssetOverrideReport::default();
    let sources = styles
        .iter_mut()
        .map(|style| &mut style.source)
        .chain(scripts.iter_mut().map(|script| &mut script.source));
    for source in sources {
        if !matches!(source, AssetSource::File { .. }) {
            continue;
        }
        report.scanned += 1;
        if let Some(public_path) = override_source(source, dir)? {
            report.overridden.push(public_path);
        }
    }
    Ok(report)
}

/// hash 由 content 派生，因此只要换掉 content，URL、`Assets::file` 查找与
/// 导出目录里的文件名会同时跟着换，浏览器与 CDN 的旧缓存自然失效。
fn override_source(source: &mut AssetSource, dir: &Path) -> Result<Option<String>, AssetDirError> {
    let AssetSource::File { logical_path, .. } = *source else {
        return Ok(None);
    };
    let public_path = source.public_path().unwrap_or(logical_path);
    let Some(relative) = relative_target(public_path) else {
        return Err(AssetDirError::UnsafeLogicalPath {
            logical_path: logical_path.to_string(),
        });
    };
    let path = dir.join(relative);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_error(&path, &error)),
    };
    let content = String::from_utf8(bytes).map_err(|_| AssetDirError::NotUtf8 { path })?;
    // 泄漏这份字符串换来 AssetSource 保持 Copy 与 'static：覆盖只在启动时发生一次，
    // 条数由已注册资产数量封顶。
    *source = AssetSource::File {
        logical_path,
        content: Box::leak(content.into_boxed_str()),
    };
    Ok(Some(public_path.to_string()))
}
