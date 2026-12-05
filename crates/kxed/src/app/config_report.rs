use crate::plugin::PluginId;
use crate::Result;
use kxed_core::{ConfigError, ConfigRepository, ConfigSection};
use std::path::Path;

/// `config` namespace：读取它本身就认领了这个 namespace。
#[derive(serde::Deserialize)]
struct ConfigPolicyConfig {
    strict: bool,
}

kxed_core::config_section!(ConfigPolicyConfig);

impl ConfigSection for ConfigPolicyConfig {
    const NAMESPACE: &'static str = "config";

    fn defaults() -> serde_json::Value {
        serde_json::json!({ "strict": true })
    }
}

/// 配置没生效时先看这一行：只列来源，不列值，值里可能有 secret。
pub(super) fn log_sources(repository: &ConfigRepository) {
    let sources = repository.sources();
    let config_dir = sources.config_dir.as_deref();
    let files = sources
        .files
        .iter()
        .map(|file| relative(file, config_dir))
        .collect::<Vec<_>>();
    tracing::info!(
        target: "kxed::config",
        environment = %sources.environment,
        environment_source = sources.environment_source.as_str(),
        config_dir = %config_dir.map_or_else(|| "none".into(), |dir| dir.display().to_string()),
        files = ?files,
        dotenv = ?sources.dotenv,
        dotenv_ignored = ?sources.dotenv_ignored,
        credentials = %sources.credentials.as_deref().map_or_else(|| "none".into(), |file| relative(file, config_dir)),
        secret_files = ?sources.secret_files,
        "configuration loaded"
    );
}

pub(super) fn strict(repository: &ConfigRepository) -> Result<bool> {
    Ok(repository.config::<ConfigPolicyConfig>()?.strict)
}

/// start 与预检都在检查未认领前调用：应用自己的 section 总是校验，plugin 的 section 在 plugin 注册时校验，返回全部错误。
pub(super) fn claim_sections(
    repository: &ConfigRepository,
    registered: &[PluginId],
) -> Vec<String> {
    kxed_core::check_registered_sections(repository, registered)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// 编入 binary 的 section 都认领自己的 namespace，剩下的只能是拼错的键（`KXED__SERVR__HTTP__BIND`），在任何 plugin 启动前判定，预检不启动 plugin 也得出同一结论。
pub(super) fn check_unclaimed(repository: &ConfigRepository, strict: bool) -> Result<()> {
    let namespaces = repository.unclaimed_namespaces();
    if namespaces.is_empty() {
        return Ok(());
    }
    if strict {
        return Err(ConfigError::UnclaimedNamespaces { namespaces }.into());
    }
    for namespace in namespaces {
        tracing::warn!(
            target: "kxed::config",
            namespace = %namespace,
            "config namespace has no schema owner and is ignored"
        );
    }
    Ok(())
}

/// 在 `App::config_rule`、`uses_config` 与 `provide_with` 的闭包之后判定，它们读过的 section 算应用自用；`strict` 的口径与未认领 namespace 相同。
pub(super) fn check_unregistered_owners(
    repository: &ConfigRepository,
    registered: &[PluginId],
    strict: bool,
) -> Result<()> {
    let sections = kxed_core::unregistered_owner_sections(repository, registered)?;
    if sections.is_empty() {
        return Ok(());
    }
    if strict {
        return Err(ConfigError::UnregisteredOwners { sections }.into());
    }
    for section in sections {
        tracing::warn!(
            target: "kxed::config",
            section = %section,
            "config section is read by a plugin this App does not register and is ignored"
        );
    }
    Ok(())
}

fn relative(file: &Path, config_dir: Option<&Path>) -> String {
    config_dir
        .and_then(|dir| file.strip_prefix(dir).ok())
        .unwrap_or(file)
        .display()
        .to_string()
}
