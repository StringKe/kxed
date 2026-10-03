use crate::layer::transform;
use crate::{AuthorizationConfig, AuthorizationMetrics, AuthorizationService};
use kxed_core::access::GuardAccessRegistry;
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginFuture, PluginStart,
};
use kxed_plugin_auth::{AuthCapability, AuthConfig, AuthGuards};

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
            let auth = ctx.config::<AuthConfig>()?;
            // 其他认证 plugin 提供 AuthCapability 时没有 AuthGuards，只能沿用 auth 配置的默认 guard。
            let mut declared = Vec::new();
            let auth_guards = ctx.require_state::<AuthGuards>().ok();
            let default = match &auth_guards {
                Some(guards) => {
                    declared.extend(guards.declared().cloned());
                    let named = config
                        .policies
                        .iter()
                        .filter_map(|rule| rule.guard.as_ref());
                    let grouped = config
                        .grouping
                        .iter()
                        .filter_map(|rule| rule.guard.as_ref());
                    let mut named = named.chain(grouped);
                    if let Some(guard) = named.find(|guard| !guards.is_declared(guard.as_str())) {
                        return Err(format!("authorization names undeclared guard {guard}").into());
                    }
                    guards.default_guard().clone()
                }
                None => auth.default_guard.clone(),
            };
            let access = ctx.require_state::<GuardAccessRegistry>().ok();
            let service =
                AuthorizationService::build(config.as_ref(), &default, access, auth_guards)?;
            declared.extend(service.policy_guards().cloned());
            let metrics = ctx.provide(AuthorizationMetrics::new(default, declared))?;
            let service = ctx.provide(service)?;
            ctx.http_transform(HttpStage::Authorization, transform(service, metrics))
        })
    }
}
