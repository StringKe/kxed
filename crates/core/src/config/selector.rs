//! environment 与 config dir 的选择。优先级：builder 显式值 > 进程环境 > `<root>/.env` > 默认值。

use super::dotenv::{DotenvFile, CONFIG_DIR_SELECTOR, ENVIRONMENT_SELECTOR, ENV_FILE_SELECTOR};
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
/// 未显式设置 `root` 与配置目录时，依次查找工作目录 `./config` 与可执行文件旁 `<exe_dir>/config`。
pub(super) fn config_dir(
    root: Option<&Path>,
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
    if let Some(directory) = selected {
        if directory.as_os_str().is_empty() {
            return Err(ConfigError::InvalidPath(CONFIG_DIR_SELECTOR.into()));
        }
        let directory = if directory.is_absolute() {
            directory
        } else {
            root.unwrap_or(Path::new(".")).join(directory)
        };
        return Ok((directory, true));
    }
    let directory = match root {
        Some(explicit) => explicit.join(DEFAULT_CONFIG_DIR),
        None => default_config_dir(),
    };
    Ok((directory, false))
}

/// 解析显式指定的 env 文件（builder `--env-file` 优先于进程变量 `KXED_ENV_FILE`）。
pub(super) fn env_file(
    root: Option<&Path>,
    configured: Option<&Path>,
    process_environment: bool,
) -> Result<Option<PathBuf>, ConfigError> {
    let selected = match configured {
        Some(path) => Some(path.to_path_buf()),
        None => process_value(ENV_FILE_SELECTOR, process_environment)?.map(PathBuf::from),
    };
    let Some(path) = selected else {
        return Ok(None);
    };
    if path.as_os_str().is_empty() {
        return Err(ConfigError::InvalidPath(ENV_FILE_SELECTOR.into()));
    }
    Ok(Some(if path.is_absolute() {
        path
    } else {
        root.unwrap_or(Path::new(".")).join(path)
    }))
}

fn default_config_dir() -> PathBuf {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf));
    resolve_default_config_dir(Path::new(DEFAULT_CONFIG_DIR), exe_dir.as_deref())
}

fn resolve_default_config_dir(cwd_config: &Path, exe_dir: Option<&Path>) -> PathBuf {
    if cwd_config.is_dir() {
        return cwd_config.to_path_buf();
    }
    if let Some(dir) = exe_dir {
        let sibling = dir.join(DEFAULT_CONFIG_DIR);
        if sibling.is_dir() {
            return sibling;
        }
    }
    cwd_config.to_path_buf()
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

#[cfg(test)]
mod tests {
    use super::resolve_default_config_dir;

    #[test]
    fn default_config_dir_prefers_cwd_then_falls_back_to_exe_sibling() {
        let cwd = tempfile::tempdir().unwrap();
        let exe = tempfile::tempdir().unwrap();
        let cwd_config = cwd.path().join("config");
        let exe_config = exe.path().join("config");

        // 都不存在时回退到 cwd/config。
        assert_eq!(
            resolve_default_config_dir(&cwd_config, Some(exe.path())),
            cwd_config
        );

        // 仅可执行文件旁存在 config/ 时选中可执行文件旁目录。
        std::fs::create_dir(&exe_config).unwrap();
        assert_eq!(
            resolve_default_config_dir(&cwd_config, Some(exe.path())),
            exe_config
        );

        // 工作目录存在 config/ 时优先使用工作目录。
        std::fs::create_dir(&cwd_config).unwrap();
        assert_eq!(
            resolve_default_config_dir(&cwd_config, Some(exe.path())),
            cwd_config
        );
    }
}
