use crate::{plugin::PluginError, ConfigError};
use thiserror::Error;

#[derive(Debug, Error)]
#[non_exhaustive]
pub enum PluginHarnessError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Plugin(#[from] PluginError),
}

impl PluginHarnessError {
    /// 真实进程会以 78 退出的那一类：配置加载失败，或 [`PluginError::is_configuration`] 为真的启动失败。
    pub fn is_configuration(&self) -> bool {
        match self {
            Self::Config(_) => true,
            Self::Plugin(error) => error.is_configuration(),
        }
    }
}
