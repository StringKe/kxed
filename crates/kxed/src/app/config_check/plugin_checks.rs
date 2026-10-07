use crate::plugin::PluginId;
use crate::ConfigRepository;
use kxed_core::ProcessCapabilities;

/// 官方 plugin 在 build 期按进程能力 fail-closed 的判定，预检按类型调用同一函数，
/// 只声明未构造的 plugin 也覆盖得到。section 本身的错误已由 claim_sections 报出。
#[cfg(feature = "livecell")]
pub(super) fn errors(
    repository: &ConfigRepository,
    registered: &[PluginId],
    capabilities: ProcessCapabilities,
) -> Vec<String> {
    if !registered.contains(&PluginId::of::<kxed_plugin_livecell::LivecellPlugin>()) {
        return Vec::new();
    }
    let Ok(section) = repository.section::<kxed_plugin_livecell::LivecellSection>() else {
        return Vec::new();
    };
    let public = capabilities.contains(ProcessCapabilities::PUBLIC_CONNECTIONS);
    section
        .forward()
        .enabled
        .forward_builds(public)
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
