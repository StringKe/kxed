use super::source::{add_config_files, present};
use super::{ConfigError, ConfigRepository};
use config::{Config, Environment};
use serde::Serialize;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

pub struct ConfigLoader {
    root: PathBuf,
    config_dir: Option<PathBuf>,
    environment: Option<String>,
    defaults: Config,
    overrides: Config,
    files: bool,
    dotenv: bool,
    process_environment: bool,
}

impl ConfigLoader {
    pub fn new() -> Self {
        Self {
            root: PathBuf::from("."),
            config_dir: None,
            environment: None,
            defaults: Config::default(),
            overrides: Config::default(),
            files: true,
            dotenv: true,
            process_environment: true,
        }
    }

    pub fn testing() -> Self {
        Self {
            environment: Some("test".into()),
            files: false,
            dotenv: false,
            process_environment: false,
            ..Self::new()
        }
    }

    pub fn root(mut self, root: impl Into<PathBuf>) -> Self {
        self.root = root.into();
        self
    }

    pub fn config_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.config_dir = Some(directory.into());
        self
    }

    pub fn read_files(mut self, enabled: bool) -> Self {
        self.files = enabled;
        self
    }

    pub fn read_dotenv(mut self, enabled: bool) -> Self {
        self.dotenv = enabled;
        self
    }

    pub fn read_process_environment(mut self, enabled: bool) -> Self {
        self.process_environment = enabled;
        self
    }

    pub fn environment(mut self, environment: impl Into<String>) -> Result<Self, ConfigError> {
        let environment = environment.into();
        validate_environment(&environment)?;
        self.environment = Some(environment);
        Ok(self)
    }

    pub fn with_default<T>(mut self, path: &str, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        self.defaults = build_layers(self.defaults, serialized_layer(path, value)?)?;
        Ok(self)
    }

    pub fn with_override<T>(mut self, path: &str, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        self.overrides = build_layers(self.overrides, serialized_layer(path, value)?)?;
        Ok(self)
    }

    pub fn load(self) -> Result<ConfigRepository, ConfigError> {
        let environment = resolve_environment(self.environment, self.process_environment)?;
        let (config_dir, selected) =
            resolve_config_dir(&self.root, self.config_dir, self.process_environment)?;
        let mut builder = Config::builder().add_source(self.defaults);
        if self.files {
            builder = add_config_files(builder, &config_dir, selected, &environment)?;
        }
        if self.dotenv {
            builder = add_dotenv(builder, &self.root.join(".env"))?;
            builder = add_dotenv(builder, &self.root.join(format!(".env.{environment}")))?;
        }
        if self.process_environment {
            validate_process_environment()?;
            builder = builder.add_source(kxed_environment(None));
        }
        let values = builder
            .add_source(self.overrides)
            .build()
            .map_err(|error| ConfigError::Sources {
                message: super::error::sanitized(&error),
            })?;
        Ok(ConfigRepository::new(values, environment))
    }
}

impl Default for ConfigLoader {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn serialized_layer<T>(path: &str, value: T) -> Result<Config, ConfigError>
where
    T: Serialize,
{
    validate_path(path)?;
    let value = serde_json::to_value(value).map_err(|error| ConfigError::Value {
        path: path.to_string(),
        message: error.to_string(),
    })?;
    super::layer::json_layer(path, value).map_err(|error| ConfigError::Value {
        path: path.to_string(),
        message: super::error::sanitized(&error),
    })
}

fn build_layers(base: Config, incoming: Config) -> Result<Config, ConfigError> {
    Config::builder()
        .add_source(base)
        .add_source(incoming)
        .build()
        .map_err(|error| ConfigError::Sources {
            message: super::error::sanitized(&error),
        })
}

fn resolve_path(root: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    }
}

fn resolve_config_dir(
    root: &Path,
    configured: Option<PathBuf>,
    process_environment: bool,
) -> Result<(PathBuf, bool), ConfigError> {
    let selected = match configured {
        Some(directory) => Some(directory),
        None if process_environment => std::env::var_os("KXED_CONFIG_DIR")
            .map(|value| os_string("KXED_CONFIG_DIR", value))
            .transpose()?
            .map(PathBuf::from),
        None => None,
    };
    let is_selected = selected.is_some();
    let directory = selected.unwrap_or_else(|| PathBuf::from("config"));
    if directory.as_os_str().is_empty() {
        return Err(ConfigError::InvalidPath("KXED_CONFIG_DIR".into()));
    }
    Ok((resolve_path(root, &directory), is_selected))
}

fn resolve_environment(
    configured: Option<String>,
    process_environment: bool,
) -> Result<String, ConfigError> {
    if let Some(environment) = configured {
        return Ok(environment);
    }
    let environment = if process_environment {
        match std::env::var_os("KXED_ENV") {
            Some(value) => os_string("KXED_ENV", value)?,
            None => "local".into(),
        }
    } else {
        "local".into()
    };
    validate_environment(&environment)?;
    Ok(environment)
}

fn validate_environment(environment: &str) -> Result<(), ConfigError> {
    let valid = !environment.is_empty()
        && environment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    valid
        .then_some(())
        .ok_or_else(|| ConfigError::InvalidEnvironment(environment.to_string()))
}

pub(crate) fn validate_path(path: &str) -> Result<(), ConfigError> {
    Config::builder()
        .set_override(path, true)
        .map(|_| ())
        .map_err(|_| ConfigError::InvalidPath(path.to_string()))
}

fn add_dotenv(
    mut builder: config::ConfigBuilder<config::builder::DefaultState>,
    path: &Path,
) -> Result<config::ConfigBuilder<config::builder::DefaultState>, ConfigError> {
    if !present(path)? {
        return Ok(builder);
    }
    let entries = dotenvy::from_path_iter(path).map_err(|error| dotenv_error(path, error))?;
    let mut values = config::Map::new();
    for entry in entries {
        let (key, value) = entry.map_err(|error| dotenv_error(path, error))?;
        reject_legacy(&key)?;
        values.insert(key, value);
    }
    builder = builder.add_source(kxed_environment(Some(values)));
    Ok(builder)
}

/// 解析错误不回显行内容（可能含 secret），io 错误保留 errno。
fn dotenv_error(path: &Path, error: dotenvy::Error) -> ConfigError {
    match error {
        dotenvy::Error::Io(source) => ConfigError::Read {
            path: path.to_path_buf(),
            source,
        },
        _ => ConfigError::Dotenv {
            path: path.to_path_buf(),
        },
    }
}

// 不开 try_parsing：它会把 `0010`、`1.10` 这类文本改写成数字再丢掉原文，类型交给 typed schema 决定。
fn kxed_environment(source: Option<config::Map<String, String>>) -> Environment {
    Environment::with_prefix("KXED")
        .prefix_separator("__")
        .separator("__")
        .source(source)
}

fn validate_process_environment() -> Result<(), ConfigError> {
    for (key, value) in std::env::vars_os() {
        let Some(key) = key.to_str() else {
            continue;
        };
        reject_legacy(key)?;
        if key.starts_with("KXED__") {
            os_string(key, value)?;
        }
    }
    Ok(())
}

// 无前缀的通用名（`ROLE`、`POD_IP`）常被 compose 插值、sidecar 或基础镜像占用，框架从不读取，只检查自身命名空间。
fn reject_legacy(name: &str) -> Result<(), ConfigError> {
    if let Some((name, replacement)) = LEGACY_ENVIRONMENT
        .iter()
        .find(|(legacy, _)| *legacy == name)
    {
        return Err(ConfigError::LegacyEnvironment { name, replacement });
    }
    Ok(())
}

fn os_string(name: &str, value: OsString) -> Result<String, ConfigError> {
    value
        .into_string()
        .map_err(|_| ConfigError::NonUnicodeEnvironment(name.to_string()))
}

const LEGACY_ENVIRONMENT: &[(&str, &str)] = &[(
    "KXED__FABRIC__ROLE",
    "KXED__SERVER__PUBLIC__ENABLED plus tasks.execution.enabled and tasks.scheduling.enabled",
)];
