use super::super::RuntimeViewState;
use crate::plugin::{PluginId, PluginResult, PluginRun, PluginStop};
use kxed_core::ConfigRepository;
use std::sync::Arc;

pub(super) fn implicit_environment(repository: &ConfigRepository) -> Option<String> {
    let sources = repository.sources();
    sources
        .has_implicit_environment_overlay()
        .then(|| sources.environment.clone())
}

#[cfg(feature = "security")]
pub(super) fn trusted_proxy_unset(repository: &ConfigRepository) -> PluginResult<bool> {
    use crate::plugin::PluginError;
    use crate::plugins::security::{SecurityConfig, TrustedProxyPolicy};
    let config = repository
        .config::<SecurityConfig>()
        .map_err(PluginError::from)?;
    Ok(config.trusted_proxy.policy == TrustedProxyPolicy::Unset)
}

#[cfg(not(feature = "security"))]
pub(super) fn trusted_proxy_unset(_repository: &ConfigRepository) -> PluginResult<bool> {
    Ok(false)
}

#[cfg(feature = "security")]
pub(crate) fn security_registered(registered: &[PluginId]) -> bool {
    registered.contains(&PluginId::of::<crate::plugins::security::SecurityPlugin>())
}

#[cfg(not(feature = "security"))]
pub(crate) fn security_registered(_registered: &[PluginId]) -> bool {
    false
}

pub(super) trait RuntimeContext {
    fn runtime_state(&self) -> PluginResult<Arc<RuntimeViewState>>;
}

macro_rules! runtime_context {
    ($context:ty) => {
        impl RuntimeContext for $context {
            fn runtime_state(&self) -> PluginResult<Arc<RuntimeViewState>> {
                self.require_state::<RuntimeViewState>()
            }
        }
    };
}

runtime_context!(PluginRun);
runtime_context!(PluginStop);
