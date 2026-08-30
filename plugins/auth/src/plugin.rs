use crate::layer::{transform, AuthRuntime};
use crate::{AuthConfig, PasswordVerifier};
use kxed_core::plugin::{
    HttpStage, Plugin, PluginCapability, PluginDependencies, PluginDrain, PluginFuture,
    PluginShutdown, PluginStart,
};
use std::sync::Arc;

pub struct AuthCapability;

impl PluginCapability for AuthCapability {}

#[derive(Default)]
pub struct AuthPlugin {
    password: Option<Arc<PasswordVerifier>>,
}

impl AuthPlugin {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Plugin for AuthPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<AuthCapability>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let config = ctx.config::<AuthConfig>()?;
            let runtime = AuthRuntime::compile(config.as_ref())?;
            let password = ctx.provide(PasswordVerifier::new(config.password, ctx.tasks()?))?;
            if let Err(error) = ctx.http_transform(HttpStage::Authentication, transform(runtime)) {
                password.close();
                return Err(error);
            }
            self.password = Some(password);
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(password) = self.password.take() {
                password.close();
            }
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            if let Some(password) = &self.password {
                password.close();
            }
            Ok(())
        })
    }
}

impl Drop for AuthPlugin {
    fn drop(&mut self) {
        if let Some(password) = &self.password {
            password.close();
        }
    }
}
