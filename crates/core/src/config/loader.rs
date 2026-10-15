use super::dotenv::DotenvFile;
use super::selector::{self, os_string, validate_environment};
use super::source::{add_config_files, LayerReport};
use super::{ConfigError, ConfigRepository, ConfigSources, EnvironmentOrigin};
use config::{Config, Environment};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Clone)]
pub struct ConfigLoader {
    root: PathBuf,
    config_dir: Option<PathBuf>,
    environment: Option<String>,
    default_environment: Option<String>,
    defaults: Config,
    section_defaults: Config,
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
            default_environment: None,
            defaults: Config::default(),
            section_defaults: Config::default(),
            overrides: Config::default(),
            files: true,
            dotenv: true,
            process_environment: true,
        }
    }

    pub fn testing() -> Self {
        Self {
            default_environment: Some("test".into()),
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

    /// 显式选择的 environment 在 config dir 存在时必须有 `environments/<env>` 目录或 `.env.<env>` 文件，
    /// 拼错的名字不会静默退回基础配置。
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

    /// 替换 `ConfigSection::defaults()` 里的一个值：任何来源写了这个键都覆盖它，`ConfigRepository::contains` 也看不到它。
    /// 测试据此换掉缺省值而不改变「没写时」的推导，例如 Task 存储没写时仍先沿用业务库。
    #[cfg(any(test, feature = "testing"))]
    pub fn with_section_default<T>(mut self, path: &str, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        self.section_defaults =
            build_layers(self.section_defaults, serialized_layer(path, value)?)?;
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
        let dotenv_file = |name: String| {
            if self.dotenv {
                DotenvFile::read(self.root.join(name))
            } else {
                Ok(None)
            }
        };
        let root_dotenv = dotenv_file(".env".into())?;
        let (environment, environment_source) = selector::environment(
            self.environment,
            self.default_environment,
            self.process_environment,
            root_dotenv.as_ref(),
        )?;
        let (config_dir, dir_selected) = selector::config_dir(
            &self.root,
            self.config_dir,
            self.process_environment,
            root_dotenv.as_ref(),
        )?;
        let mut builder = Config::builder().add_source(self.defaults);
        let mut layers = LayerReport::default();
        if self.files {
            (builder, layers) = add_config_files(builder, &config_dir, dir_selected, &environment)?;
        }
        let environment_dotenv = dotenv_file(format!(".env.{environment}"))?;
        if let Some(file) = &environment_dotenv {
            file.reject_selectors()?;
        }
        let environment_overlay = layers.environment_found || environment_dotenv.is_some();
        if environment_source != EnvironmentOrigin::Default
            && layers.config_dir.is_some()
            && !environment_overlay
        {
            return Err(ConfigError::MissingEnvironment {
                path: config_dir.join("environments").join(&environment),
                environment,
            });
        }
        let mut dotenv = Vec::new();
        let mut dotenv_ignored = Vec::new();
        for file in [root_dotenv, environment_dotenv].into_iter().flatten() {
            builder = file.add_to(builder, &mut dotenv_ignored);
            dotenv.push(file.into_path());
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
        let sources = ConfigSources {
            environment,
            environment_source,
            environment_overlay,
            config_dir: layers.config_dir,
            files: layers.files,
            dotenv,
            dotenv_ignored,
            process_environment: self.process_environment,
        };
        Ok(ConfigRepository::new(
            values,
            sources,
            self.section_defaults,
        ))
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

pub(crate) fn validate_path(path: &str) -> Result<(), ConfigError> {
    Config::builder()
        .set_override(path, true)
        .map(|_| ())
        .map_err(|_| ConfigError::InvalidPath(path.to_string()))
}

// 不开 try_parsing：它会把 `0010`、`1.10` 这类文本改写成数字再丢掉原文，类型交给 typed schema 决定。
pub(super) fn kxed_environment(source: Option<config::Map<String, String>>) -> Environment {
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
pub(super) fn reject_legacy(name: &str) -> Result<(), ConfigError> {
    if let Some((name, replacement)) = LEGACY_ENVIRONMENT
        .iter()
        .find(|(legacy, _)| *legacy == name)
    {
        return Err(ConfigError::LegacyEnvironment { name, replacement });
    }
    Ok(())
}

const LEGACY_ENVIRONMENT: &[(&str, &str)] = &[(
    "KXED__FABRIC__ROLE",
    "KXED__SERVER__PUBLIC__ENABLED plus tasks.execution.enabled and tasks.scheduling.enabled",
)];
