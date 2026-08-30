use crate::layer::transform;
use crate::{AuthorizationConfig, AuthorizationService};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginStart,
};
use kxed_plugin_auth::AuthCapability;

pub struct AuthorizationCapability;

impl PluginCapability for AuthorizationCapability {}

#[derive(Default)]
pub struct AuthorizationPlugin;

impl AuthorizationPlugin {
    pub fn new() -> Self {
        Self
    }
}

impl Plugin for AuthorizationPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies
            .require_capability::<AuthCapability>()
            .provide_capability::<AuthorizationCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<AuthorizationConfig>()?;
            let service = ctx.provide(AuthorizationService::build(config.as_ref()).await?)?;
            ctx.http_transform(HttpStage::Authorization, transform(service))
        })
    }
}
