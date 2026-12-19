use std::fmt;

/// 登记主机映射、构造产物位置或校验 `site_mount` 配置时的错误。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum SiteMountError {
    /// 主机名不是不带端口与通配符的裸域名。
    Host(String),
    /// 产物前缀或版本含空段、`.`、`..`、反斜杠或控制字符。
    Artifact(String),
    /// `site_mount.*` 配置值不可用。
    Config(String),
}

impl fmt::Display for SiteMountError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Host(message) => write!(f, "invalid site mount host: {message}"),
            Self::Artifact(message) => {
                write!(f, "invalid site mount artifact: {message}")
            }
            Self::Config(message) => write!(f, "invalid site_mount config: {message}"),
        }
    }
}

impl std::error::Error for SiteMountError {}
