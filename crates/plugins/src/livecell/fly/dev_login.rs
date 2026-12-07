use super::FlyAccountConfig;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{ConfigError, ConfigSection};
use serde::Deserialize;

/// 默认最短密码字符数安全基线；低于此值仅允许在 `KXED_ENV=local` 且 debug 构建中启用。
pub(crate) const DEFAULT_MIN_PASSWORD_CHARS: usize = 12;
const MAX_MIN_PASSWORD_CHARS: usize = 256;

/// `[fly.accounts.dev_login]` 本地开发登录页自动预填配置，仅允许在 `KXED_ENV=local` 且 debug 构建中启用。
#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
#[non_exhaustive]
pub struct FlyDevLoginConfig {
    pub username: String,
    pub password: String,
}

impl std::fmt::Debug for FlyDevLoginConfig {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("FlyDevLoginConfig")
            .field("username", &self.username)
            .field("password", &"[REDACTED]")
            .finish()
    }
}

impl FlyDevLoginConfig {
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if self.username.trim().is_empty() || self.username.chars().any(char::is_control) {
            return Err(section_error(
                "dev_login.username must be a non-empty name without control characters",
            ));
        }
        if self.password.is_empty() || self.password.chars().any(char::is_control) {
            return Err(section_error(
                "dev_login.password must be non-empty without control characters",
            ));
        }
        Ok(())
    }
}

pub(crate) fn validate_min_password_chars(
    min_password_chars: Option<usize>,
) -> Result<(), ConfigError> {
    if let Some(min) = min_password_chars {
        if !(1..=MAX_MIN_PASSWORD_CHARS).contains(&min) {
            return Err(section_error(
                "min_password_chars must be between 1 and 256",
            ));
        }
    }
    Ok(())
}

/// 双重安全门禁：`min_password_chars < 12` 或配置了 `dev_login` 时，必须同时处于 `KXED_ENV=local` 且 debug 构建。
pub(crate) fn check_dev_only_options(
    config: &FlyAccountConfig,
    environment: &str,
    debug_build: bool,
) -> Result<(), ConfigError> {
    let low_min_password = config
        .min_password_chars
        .is_some_and(|min| min < DEFAULT_MIN_PASSWORD_CHARS);
    let has_dev_login = config.dev_login.is_some();
    if !low_min_password && !has_dev_login {
        return Ok(());
    }
    let feature = match (low_min_password, has_dev_login) {
        (true, true) => "min_password_chars < 12 and dev_login",
        (true, false) => "min_password_chars < 12",
        (false, true) => "dev_login",
        (false, false) => unreachable!(),
    };
    if !debug_build {
        return Err(section_error(&format!(
            "{feature} is only allowed in debug builds (cfg!(debug_assertions)) and is forbidden in release builds"
        )));
    }
    if environment != "local" {
        return Err(section_error(&format!(
            "{feature} is only allowed when KXED_ENV=local (current environment: `{environment}`)"
        )));
    }
    Ok(())
}

pub(crate) fn check_probe(probe: &ProcessLocalProbe) -> PluginResult {
    let config = probe.config::<FlyAccountConfig>()?;
    check_dev_only_options(&config, probe.environment(), cfg!(debug_assertions))
        .map_err(PluginError::from)?;
    config
        .sso
        .validate_for_environment(probe.environment())
        .map_err(PluginError::config)
}

pub(crate) fn check_run(
    context: &PluginRun,
    config: &FlyAccountConfig,
) -> PluginResult<Option<FlyDevLoginConfig>> {
    let environment = context.config_repository()?.environment().to_owned();
    check_dev_only_options(config, &environment, cfg!(debug_assertions))
        .map_err(PluginError::from)?;
    Ok(active_dev_login(
        config,
        &environment,
        cfg!(debug_assertions),
    ))
}

pub(crate) fn active_dev_login(
    config: &FlyAccountConfig,
    environment: &str,
    debug_build: bool,
) -> Option<FlyDevLoginConfig> {
    if environment == "local" && debug_build {
        config.dev_login.clone()
    } else {
        None
    }
}

fn section_error(message: &str) -> ConfigError {
    ConfigError::Section {
        namespace: FlyAccountConfig::NAMESPACE,
        message: message.to_string(),
    }
}
