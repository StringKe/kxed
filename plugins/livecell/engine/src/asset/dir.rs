//! 本地覆盖目录与导出目录共用的守卫：目录状态判定、逻辑路径的相对化，
//! 以及两个方向共用的错误域。

use std::path::{Component, Path, PathBuf};
use thiserror::Error;

/// 覆盖与导出都必须显式失败：静默降级会让运维以为改动已经生效，
/// 而浏览器仍在用 binary 内嵌的那一份。
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum AssetDirError {
    #[error("asset directory {} does not exist", dir.display())]
    Missing { dir: PathBuf },
    #[error("asset path {} is not a directory", dir.display())]
    NotADirectory { dir: PathBuf },
    #[error("asset path {} is unusable: {message}", path.display())]
    Io { path: PathBuf, message: String },
    #[error("asset file {} is not valid UTF-8", path.display())]
    NotUtf8 { path: PathBuf },
    /// 已注册资产的 logical path 不能相对化时拒绝整次操作，
    /// 磁盘访问因此永远停在导出目录内部。
    #[error("asset logical path {logical_path:?} cannot resolve inside an asset directory")]
    UnsafeLogicalPath { logical_path: String },
}

pub(super) fn io_error(path: &Path, error: &std::io::Error) -> AssetDirError {
    AssetDirError::Io {
        path: path.to_path_buf(),
        message: error.to_string(),
    }
}

/// 目录必须已经存在：自动创建会把配置写错的路径变成一个空目录，
/// 覆盖与导出双双静默失效。
pub(super) fn ensure_directory(dir: &Path) -> Result<(), AssetDirError> {
    match std::fs::metadata(dir) {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        Ok(_) => Err(AssetDirError::NotADirectory {
            dir: dir.to_path_buf(),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(AssetDirError::Missing {
            dir: dir.to_path_buf(),
        }),
        Err(error) => Err(io_error(dir, &error)),
    }
}

/// 磁盘查找只接受已注册资产的 logical path，且逐段拒绝空段、`.`、`..`、
/// 分隔符与卷前缀；请求路径永远到不了这里，路径穿越因此不可达。
pub(super) fn relative_target(public_path: &str) -> Option<PathBuf> {
    if public_path.is_empty() {
        return None;
    }
    let mut target = PathBuf::new();
    for segment in public_path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return None;
        }
        if segment.contains('\\') || segment.contains(':') || segment.contains('\0') {
            return None;
        }
        target.push(segment);
    }
    if target
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return None;
    }
    target.file_name()?;
    Some(target)
}
