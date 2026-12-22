use super::credentials::{self, CredentialsFile};
use super::dotenv::DotenvFile;
use super::layer::build_layers;
pub(crate) use super::layer::{serialized_layer, validate_path};
use super::secret_files;
use super::selector::{self, validate_environment, ConfigLayout};
use super::source::{add_config_files, LayerReport};
use super::{ConfigError, ConfigRepository, ConfigSources, EnvironmentOrigin};
use crate::SecretString;
use config::{Config, Environment};
use serde::Serialize;
use std::path::PathBuf;

#[derive(Clone)]
pub struct ConfigLoader {
    root: Option<PathBuf>,
    config_dir: Option<PathBuf>,
    env_file: Option<PathBuf>,
    environment: Option<String>,
    default_environment: Option<String>,
    defaults: Config,
    section_defaults: Config,
    overrides: Config,
    #[cfg(feature = "testing")]
    pub(crate) disabled_in_tests: Vec<(crate::plugin::PluginId, &'static str)>,
    files: bool,
    dotenv: bool,
    process_environment: bool,
    credentials_key: Option<SecretString>,
    credentials_dir: Option<PathBuf>,
}

impl ConfigLoader {
    pub fn new() -> Self {
        Self {
            root: None,
            config_dir: None,
            env_file: None,
            environment: None,
            default_environment: None,
            defaults: Config::default(),
            section_defaults: Config::default(),
            overrides: Config::default(),
            #[cfg(feature = "testing")]
            disabled_in_tests: Vec::new(),
            files: true,
            dotenv: true,
            process_environment: true,
            credentials_key: None,
            credentials_dir: None,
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
        self.root = Some(root.into());
        self
    }

    pub fn config_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.config_dir = Some(directory.into());
        self
    }

    /// 显式指定要加载的 dotenv 文件路径（优先于 `KXED_ENV_FILE` 与默认 `<root>/.env`）；文件不存在时 fail-closed 报错。
    pub fn env_file(mut self, path: impl Into<PathBuf>) -> Self {
        self.env_file = Some(path.into());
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

    /// 显式选择的 environment 在 config dir 存在时必须有 `environments/<env>` 目录或 `.env.<env>` 文件，拼错的名字不会静默退回基础配置。
    pub fn environment(mut self, environment: impl Into<String>) -> Result<Self, ConfigError> {
        let environment = environment.into();
        validate_environment(&environment)?;
        self.environment = Some(environment);
        Ok(self)
    }

    /// 解开 `<config-dir>/credentials/<environment>.toml.enc` 的密钥，优先于进程环境变量 `KXED_CREDENTIALS_KEY`；
    /// 写法与 `app.key` 相同（标准 base64，至少 64 字节）。
    pub fn credentials_key(mut self, key: impl Into<SecretString>) -> Self {
        self.credentials_key = Some(key.into());
        self
    }

    /// 指定 systemd 风格的只读凭据目录（优先于进程环境变量 `CREDENTIALS_DIRECTORY`）。
    pub fn credentials_dir(mut self, directory: impl Into<PathBuf>) -> Self {
        self.credentials_dir = Some(directory.into());
        self
    }

    /// 按 `load` 的同一规则解析出当前环境的加密配置文件与密钥，供 `credentials show` 与 `credentials update` 使用。
    #[doc(hidden)]
    pub fn credentials_file(&self) -> Result<CredentialsFile, ConfigError> {
        let root_dotenv = self.root_dotenv_file()?;
        let (environment, _) = selector::environment(
            self.environment.clone(),
            self.default_environment.clone(),
            self.process_environment,
            root_dotenv.as_ref(),
        )?;
        let (config_dir, _) = selector::config_dir(
            self.root.as_deref(),
            self.config_dir.clone(),
            self.process_environment,
            root_dotenv.as_ref(),
        )?;
        let key = self.resolved_key()?;
        Ok(CredentialsFile::new(&config_dir, environment, key))
    }

    /// 以 `base` 为当前目录，按 `load` 的同一规则解析 root、config dir 与 environment，不读配置文件也不要求目录已存在，供 `setup` 建目录。
    #[doc(hidden)]
    pub fn layout(&self, base: &std::path::Path) -> Result<ConfigLayout, ConfigError> {
        let joined: PathBuf = base.join(self.root_path()).components().collect();
        let loader = Self {
            root: Some(joined.clone()),
            ..self.clone()
        };
        let root_dotenv = loader.root_dotenv_file()?;
        let (environment, environment_source) = selector::environment(
            loader.environment.clone(),
            loader.default_environment.clone(),
            loader.process_environment,
            root_dotenv.as_ref(),
        )?;
        let (config_dir, _) = selector::config_dir(
            loader.root.as_deref(),
            loader.config_dir.clone(),
            loader.process_environment,
            root_dotenv.as_ref(),
        )?;
        Ok(ConfigLayout {
            root: joined,
            config_dir,
            environment,
            environment_source,
        })
    }

    pub fn with_default<T>(mut self, path: &str, value: T) -> Result<Self, ConfigError>
    where
        T: Serialize,
    {
        self.defaults = build_layers(self.defaults, serialized_layer(path, value)?)?;
        Ok(self)
    }

    /// 替换 `ConfigSection::defaults()` 里的一个值：任何来源写了这个键都覆盖它，`ConfigRepository::contains` 也看不到它。
    /// 所以没编入或没注册这个 section 的 binary 不受影响；测试据此换缺省值而不改变「没写时」的推导，桌面 profile 据此改 cookie 缺省。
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

    pub fn load(mut self) -> Result<ConfigRepository, ConfigError> {
        let root_dotenv = self.root_dotenv_file()?;
        let (environment, environment_source) = selector::environment(
            self.environment.take(),
            self.default_environment.take(),
            self.process_environment,
            root_dotenv.as_ref(),
        )?;
        let (config_dir, dir_selected) = selector::config_dir(
            self.root.as_deref(),
            self.config_dir.take(),
            self.process_environment,
            root_dotenv.as_ref(),
        )?;
        let mut builder = Config::builder().add_source(std::mem::take(&mut self.defaults));
        let mut layers = LayerReport::default();
        let mut credentials = None;
        if self.files {
            (builder, layers) = add_config_files(builder, &config_dir, dir_selected, &environment)?;
            let file = CredentialsFile::new(&config_dir, environment.clone(), self.resolved_key()?);
            if let Some(loaded) = file.load()? {
                builder = builder.add_source(loaded.layer);
                credentials = Some((file.path().to_path_buf(), loaded.keys));
            }
        }
        let environment_dotenv = self.dotenv_file(format!(".env.{environment}"))?;
        if let Some(file) = &environment_dotenv {
            file.reject_selectors()?;
        }
        // 只有加密配置文件、没有 `environments/<env>` 目录的部署同样算显式选中的环境存在。
        let environment_overlay =
            layers.environment_found || environment_dotenv.is_some() || credentials.is_some();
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
        let mut secret_files = Vec::new();
        let mut secret_keys = Vec::new();
        if let Some(dir) = secret_files::resolve_credentials_dir(
            self.credentials_dir.as_deref(),
            self.process_environment,
        )? {
            let loaded = secret_files::load_credentials_dir(&dir)?;
            if !loaded.env_map.is_empty() {
                builder = builder.add_source(kxed_environment(Some(loaded.env_map)));
            }
            secret_files.extend(loaded.files);
            secret_keys.extend(loaded.keys);
        }
        if self.process_environment {
            let loaded = secret_files::load_process_env(std::env::vars_os())?;
            builder = builder.add_source(kxed_environment(Some(loaded.env_map)));
            secret_files.extend(loaded.files);
            secret_keys.extend(loaded.keys);
        }
        let values = builder
            .add_source(self.overrides)
            .build()
            .map_err(|error| ConfigError::Sources {
                message: super::error::sanitized(&error),
            })?;
        let (credentials, credential_keys) = credentials.unzip();
        let mut credential_keys = credential_keys.unwrap_or_default();
        credential_keys.extend(secret_keys);
        let sources = ConfigSources {
            environment,
            environment_source,
            environment_overlay,
            config_dir: layers.config_dir,
            files: layers.files,
            dotenv,
            dotenv_ignored,
            process_environment: self.process_environment,
            credentials,
            secret_files,
            credential_keys,
        };
        Ok(ConfigRepository::new(
            values,
            sources,
            self.section_defaults,
        ))
    }

    fn root_path(&self) -> &std::path::Path {
        self.root.as_deref().unwrap_or(std::path::Path::new("."))
    }

    fn root_dotenv_file(&self) -> Result<Option<DotenvFile>, ConfigError> {
        if let Some(path) = selector::env_file(
            self.root.as_deref(),
            self.env_file.as_deref(),
            self.process_environment,
        )? {
            return DotenvFile::read_required(path).map(Some);
        }
        self.dotenv_file(".env".into())
    }

    fn dotenv_file(&self, name: String) -> Result<Option<DotenvFile>, ConfigError> {
        if self.dotenv {
            DotenvFile::read(self.root_path().join(name))
        } else {
            Ok(None)
        }
    }

    fn resolved_key(&self) -> Result<Option<SecretString>, ConfigError> {
        if let Some(key) = &self.credentials_key {
            return Ok(Some(key.clone()));
        }
        if let Some(key) = credentials::process_key(self.process_environment)? {
            return Ok(Some(key));
        }
        let dir = secret_files::resolve_credentials_dir(
            self.credentials_dir.as_deref(),
            self.process_environment,
        )?;
        secret_files::resolve_credentials_key_fallback(self.process_environment, dir.as_deref())
    }
}

impl Default for ConfigLoader {
    fn default() -> Self {
        Self::new()
    }
}

// 不开 try_parsing：它会把 `0010`、`1.10` 这类文本改写成数字再丢掉原文，类型交给 typed schema 决定。
pub(super) fn kxed_environment(source: Option<config::Map<String, String>>) -> Environment {
    Environment::with_prefix("KXED")
        .prefix_separator("__")
        .separator("__")
        .source(source)
}
