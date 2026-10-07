use crate::plugin::PluginId;
use crate::{ConfigError, ConfigRepository, ConfigSection, Result};
use std::path::Path;

/// `config` namespace：读取它本身就认领了这个 namespace。
#[derive(serde::Deserialize)]
struct ConfigPolicySection {
    strict: bool,
}

kxed_core::config_section!(ConfigPolicySection);

impl ConfigSection for ConfigPolicySection {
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
        "configuration loaded"
    );
}

pub(super) fn strict(repository: &ConfigRepository) -> Result<bool> {
    Ok(repository.section::<ConfigPolicySection>()?.strict)
}

/// start 与预检都在检查未认领前调用：读取本 App 认领的已登记 section，返回全部错误。
pub(super) fn claim_sections(
    repository: &ConfigRepository,
    registered: &[PluginId],
) -> Vec<String> {
    kxed_core::check_registered_sections(repository, registered)
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// 紧接 `claim_sections`、在任何 plugin 启动前检查：plugin 启动时顺带读到的 namespace 不算认领，
/// 预检不启动 plugin 也能得出同一结论。拼错第一段的配置（`KXED__SERVR__HTTP__BIND`）不属于任何 schema。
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

fn relative(file: &Path, config_dir: Option<&Path>) -> String {
    config_dir
        .and_then(|dir| file.strip_prefix(dir).ok())
        .unwrap_or(file)
        .display()
        .to_string()
}
