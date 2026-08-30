use crate::layer::build_transform;
use crate::rate::BoundedForwardedKey;
use crate::{SecurityConfig, TrustedProxyPolicy};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginStart,
};
use tower_governor::key_extractor::GlobalKeyExtractor;

pub struct SecurityCapability;

impl PluginCapability for SecurityCapability {}

#[derive(Clone, Copy, Debug, Default)]
pub struct SecurityPlugin;

impl SecurityPlugin {
    pub const fn new() -> Self {
        Self
    }
}

impl Plugin for SecurityPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<SecurityCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<SecurityConfig>()?;
            match config.trusted_proxy.policy {
                TrustedProxyPolicy::Disabled => {
                    let transform = build_transform(config.as_ref(), GlobalKeyExtractor)?;
                    ctx.http_transform(HttpStage::Security, transform)
                }
                TrustedProxyPolicy::ForwardedHeaders => {
                    let extractor = BoundedForwardedKey::new(&config.trusted_proxy);
                    let transform = build_transform(config.as_ref(), extractor)?;
                    ctx.http_transform(HttpStage::Security, transform)
                }
            }
        })
    }
}
