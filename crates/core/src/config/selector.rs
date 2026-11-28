//! environment 与 config dir 的选择。优先级：builder 显式值 > 进程环境 > `<root>/.env` > 默认值。

use super::dotenv::{DotenvFile, CONFIG_DIR_SELECTOR, ENVIRONMENT_SELECTOR};
use super::{ConfigError, EnvironmentOrigin};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// [`ConfigLoader::layout`](super::ConfigLoader::layout) 的结果：路径都已拼到调用方给的当前目录下。
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct ConfigLayout {
    pub root: PathBuf,
    pub config_dir: PathBuf,
    pub environment: String,
    pub environment_source: EnvironmentOrigin,
}

const DEFAULT_ENVIRONMENT: &str = "local";
const DEFAULT_CONFIG_DIR: &str = "config";

/// `fallback` 是 `ConfigLoader::testing()` 内置的 `test`，与默认 `local` 同级，都不算显式选择。
pub(super) fn environment(
    selected: Option<String>,
    fallback: Option<String>,
    process_environment: bool,
    dotenv: Option<&DotenvFile>,
) -> Result<(String, EnvironmentOrigin), ConfigError> {
    if let Some(environment) = selected {
        return Ok((environment, EnvironmentOrigin::Builder));
    }
    let (environment, source) = match process_value(ENVIRONMENT_SELECTOR, process_environment)? {
        Some(value) => (value, EnvironmentOrigin::Process),
        None => match dotenv.and_then(|file| file.selector(ENVIRONMENT_SELECTOR)) {
            Some(value) => (value.to_owned(), EnvironmentOrigin::Dotenv),
            None => (
                fallback.unwrap_or_else(|| DEFAULT_ENVIRONMENT.into()),
                EnvironmentOrigin::Default,
            ),
        },
    };
    validate_environment(&environment)?;
    Ok((environment, source))
}

/// 返回解析后的目录与是否显式选择；显式选择的目录不存在时由读取层 fail-closed。
pub(super) fn config_dir(
    root: &Path,
    configured: Option<PathBuf>,
    process_environment: bool,
    dotenv: Option<&DotenvFile>,
) -> Result<(PathBuf, bool), ConfigError> {
    let selected = match configured {
        Some(directory) => Some(directory),
        None => process_value(CONFIG_DIR_SELECTOR, process_environment)?
            .or_else(|| {
                dotenv
                    .and_then(|file| file.selector(CONFIG_DIR_SELECTOR))
                    .map(str::to_owned)
            })
            .map(PathBuf::from),
    };
    let is_selected = selected.is_some();
    let directory = selected.unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG_DIR));
    if directory.as_os_str().is_empty() {
        return Err(ConfigError::InvalidPath(CONFIG_DIR_SELECTOR.into()));
    }
    let directory = if directory.is_absolute() {
        directory
    } else {
        root.join(directory)
    };
    Ok((directory, is_selected))
}

pub(super) fn validate_environment(environment: &str) -> Result<(), ConfigError> {
    let valid = !environment.is_empty()
        && environment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    valid
        .then_some(())
        .ok_or_else(|| ConfigError::InvalidEnvironment(environment.to_string()))
}

pub(super) fn os_string(name: &str, value: OsString) -> Result<String, ConfigError> {
    value
        .into_string()
        .map_err(|_| ConfigError::NonUnicodeEnvironment(name.to_string()))
}

fn process_value(name: &str, enabled: bool) -> Result<Option<String>, ConfigError> {
    if !enabled {
        return Ok(None);
    }
    std::env::var_os(name)
        .map(|value| os_string(name, value))
        .transpose()
}
