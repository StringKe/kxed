use crate::plugin::PluginId;
use kxed_core::{ConfigRepository, ProcessCapabilities};

/// 官方 plugin 在 build 期按进程能力 fail-closed 的判定，预检按类型调用同一函数，只声明未构造的 plugin 也覆盖得到。section 本身的错误已由 claim_sections 报出。
#[cfg(feature = "livecell")]
pub(super) fn errors(
    repository: &ConfigRepository,
    registered: &[PluginId],
    capabilities: ProcessCapabilities,
) -> Vec<String> {
    if !registered.contains(&PluginId::of::<kxed_plugins::livecell::LivecellPlugin>()) {
        return Vec::new();
    }
    let Ok(section) = repository.config::<kxed_plugins::livecell::LivecellConfig>() else {
        return Vec::new();
    };
    let public = capabilities.contains(ProcessCapabilities::PUBLIC_CONNECTIONS);
    section
        .forward()
        .enabled
        .should_build_forward(public)
        .err()
        .map(|error| error.to_string())
        .into_iter()
        .collect()
}

#[cfg(not(feature = "livecell"))]
pub(super) fn errors(
    _repository: &ConfigRepository,
    _registered: &[PluginId],
    _capabilities: ProcessCapabilities,
) -> Vec<String> {
    Vec::new()
}

/// `mesh.enabled = true` 时 `mesh.allow_ips` 与 `mesh.require_tls` 依赖 `SecurityPlugin` 还原客户端 IP 与协议；
/// 缺少 `SecurityPlugin` 或 `security.trusted_proxy.policy` 仍为 `unset` 时给出非阻断提示。
#[cfg(feature = "mesh")]
pub(super) fn mesh_trusted_proxy_hint(
    repository: &ConfigRepository,
    registered: &[PluginId],
) -> Option<String> {
    if !registered.contains(&PluginId::of::<kxed_plugins::mesh::MeshPlugin>()) {
        return None;
    }
    let mesh = repository.config::<kxed_plugins::mesh::MeshConfig>().ok()?;
    if !mesh.enabled {
        return None;
    }
    let trusted_proxy_configured = {
        #[cfg(feature = "security")]
        {
            use crate::plugins::security::{SecurityConfig, SecurityPlugin, TrustedProxyPolicy};
            registered.contains(&PluginId::of::<SecurityPlugin>())
                && repository
                    .config::<SecurityConfig>()
                    .ok()
                    .is_some_and(|cfg| cfg.trusted_proxy.policy != TrustedProxyPolicy::Unset)
        }
        #[cfg(not(feature = "security"))]
        {
            false
        }
    };
    (!trusted_proxy_configured).then(|| {
        "mesh.enabled is true without a configured security.trusted_proxy.policy: behind a reverse proxy mesh.allow_ips and mesh.require_tls cannot verify forwarded client IPs or HTTPS; register SecurityPlugin and set security.trusted_proxy.policy to \"forwarded_headers\" (with cidrs) or \"peer\" when peers connect directly".to_owned()
    })
}

#[cfg(not(feature = "mesh"))]
pub(super) fn mesh_trusted_proxy_hint(
    _repository: &ConfigRepository,
    _registered: &[PluginId],
) -> Option<String> {
    None
}
