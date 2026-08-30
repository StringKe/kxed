use crate::{plugin::PluginError, ConfigError};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum PluginHarnessError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Plugin(#[from] PluginError),
}
