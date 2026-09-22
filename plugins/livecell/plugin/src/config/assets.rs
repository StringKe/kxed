//! `livecell.assets` 的取值域：本地覆盖来源、导出目标与引用前缀。
//! 解析顺序是 local path > binary，三个键互相独立，都不设时行为与今天一致。

use kxed_core::ConfigError;
use std::path::Path;

const MAX_BASE_URL_BYTES: usize = 2_048;
const MAX_DIR_BYTES: usize = 4_096;
const FORBIDDEN_URL_CHARS: &[char] = &['"', '\'', '<', '>', '\\', '`'];

/// 三个键都用空串表示未设置。环境变量只能提供字符串，用 null 表达「不设」会让
/// 同一个键在文件与环境变量两条来源下写法不一致。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Deserialize)]
#[serde(default)]
pub struct AssetSettings {
    local_dir: String,
    publish_dir: String,
    base_url: String,
}

impl AssetSettings {
    /// 覆盖来源：进程启动时按已注册资产的 logical path 在这个目录里找同名文件，
    /// 命中就用磁盘那一份并重算 content hash。目录必须全集群一致。
    pub fn local_dir(&self) -> Option<&Path> {
        non_empty(&self.local_dir).map(Path::new)
    }

    /// 导出目标：当前生效的资产写成 `<hash>/<public path>`，供静态服务直接读。
    pub fn publish_dir(&self) -> Option<&Path> {
        non_empty(&self.publish_dir).map(Path::new)
    }

    /// 引用前缀：设置后 Layout 的 `<link>` 与 `<script>` 指向它，
    /// `/_livecell/assets/` 路由保留为 fallback。
    pub fn base_url(&self) -> Option<&str> {
        non_empty(&self.base_url)
    }

    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        validate_dir("assets.local_dir", &self.local_dir)?;
        validate_dir("assets.publish_dir", &self.publish_dir)?;
        validate_base_url(&self.base_url)
    }
}

fn non_empty(value: &str) -> Option<&str> {
    (!value.is_empty()).then_some(value)
}

/// 目录本身存不存在由启动期的解析回答，配置层只挡住必然写错的形状：
/// 首尾空白与 NUL 只会来自误拷贝，留到 open 阶段报错更难定位。
fn validate_dir(field: &str, value: &str) -> Result<(), ConfigError> {
    if value.is_empty() {
        return Ok(());
    }
    if value.len() > MAX_DIR_BYTES {
        return Err(super::config_error(format!(
            "{field} must be at most {MAX_DIR_BYTES} bytes"
        )));
    }
    if value.trim() != value || value.contains('\0') {
        return Err(super::config_error(format!(
            "{field} must not contain surrounding whitespace or NUL"
        )));
    }
    Ok(())
}

/// 前缀最终写进 HTML 属性，也决定浏览器去哪台机器取资产：只接受站内绝对路径
/// 与 http/https 绝对 URL，其余一律 fail-closed。
fn validate_base_url(value: &str) -> Result<(), ConfigError> {
    if value.is_empty() {
        return Ok(());
    }
    let field = "assets.base_url";
    if value.len() > MAX_BASE_URL_BYTES {
        return Err(super::config_error(format!(
            "{field} must be at most {MAX_BASE_URL_BYTES} bytes"
        )));
    }
    if value
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
        || value.contains(FORBIDDEN_URL_CHARS)
    {
        return Err(super::config_error(format!(
            "{field} must not contain whitespace, control characters or HTML delimiters"
        )));
    }
    if value.contains("..") {
        return Err(super::config_error(format!(
            "{field} must not contain a `..` segment"
        )));
    }
    if value.contains('?') || value.contains('#') {
        return Err(super::config_error(format!(
            "{field} must not carry a query string or fragment"
        )));
    }
    validate_base_url_origin(field, value)
}

fn validate_base_url_origin(field: &str, value: &str) -> Result<(), ConfigError> {
    let authority = match value.split_once("://") {
        Some(("http" | "https", rest)) => rest,
        Some(_) => {
            return Err(super::config_error(format!(
                "{field} must use the http or https scheme"
            )))
        }
        None => {
            return if value.starts_with('/') && !value.starts_with("//") {
                Ok(())
            } else {
                Err(super::config_error(format!(
                    "{field} must be an absolute path starting with `/` or an http(s) URL"
                )))
            }
        }
    };
    let host = authority.split('/').next().unwrap_or_default();
    if host.is_empty() {
        return Err(super::config_error(format!("{field} must name a host")));
    }
    Ok(())
}
