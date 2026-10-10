//! `FlyAccountPlugin::database` 在同一个 plugin 里接好 Session 与 Auth：认证记录与 session 存进 `SeaOrmPlugin` 的库，
//! start 时建表，各 hook 按 Session、Auth、Fly 账户的顺序转发，停机与回滚反序。

use super::FlyAccounts;
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginId, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::ProcessLocalUse;
use kxed_plugin_auth::{AuthCapability, AuthGuard, AuthPlugin};
use kxed_plugin_session::SessionPlugin;
use std::sync::Arc;

pub(super) struct Stores {
    session: SessionPlugin,
    auth: AuthPlugin,
}

impl Stores {
    pub(super) fn new(accounts: &Arc<FlyAccounts>) -> Self {
        let auth = match accounts.guard() {
            None => AuthPlugin::new()
                .with_database(accounts.clone())
                .with_sessions(),
            Some(guard) => AuthPlugin::new().guard(
                AuthGuard::from(guard.clone())
                    .with_database(accounts.clone())
                    .with_sessions(),
            ),
        };
        Self {
            session: SessionPlugin::database(),
            auth,
        }
    }

    pub(super) fn embedded() -> Vec<PluginId> {
        vec![
            PluginId::of::<SessionPlugin>(),
            PluginId::of::<AuthPlugin>(),
        ]
    }

    /// Auth 的声明要求本 plugin 自己提供的 `SessionCapability`，这里只取 Session 的声明，再补上 Auth 提供的能力。
    pub(super) fn declare(&self, declaration: &mut PluginDeclaration) {
        self.session.declare(declaration);
        declaration.provide_capability::<AuthCapability>();
    }

    pub(super) fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        self.session.build(ctx)?;
        self.auth.build(ctx)
    }

    pub(super) fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        self.session.check_config(probe)?;
        self.auth.check_config(probe)
    }

    pub(super) fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let mut surfaces = self.session.process_local_surfaces(probe)?;
        surfaces.extend(self.auth.process_local_surfaces(probe)?);
        Ok(surfaces)
    }

    pub(super) async fn start(&mut self, ctx: &PluginRun) -> PluginResult {
        self.session.start(ctx.clone()).await?;
        self.auth.start(ctx.clone()).await
    }

    pub(super) async fn ready(&mut self, ctx: &PluginRun) -> PluginResult {
        self.session.ready(ctx.clone()).await?;
        self.auth.ready(ctx.clone()).await
    }

    pub(super) async fn begin_drain(&mut self, ctx: &PluginStop) -> PluginResult {
        let auth = self.auth.begin_drain(ctx.clone()).await;
        let session = self.session.begin_drain(ctx.clone()).await;
        auth.and(session)
    }

    pub(super) async fn drain(&mut self, ctx: &PluginStop) -> PluginResult {
        let auth = self.auth.drain(ctx.clone()).await;
        let session = self.session.drain(ctx.clone()).await;
        auth.and(session)
    }

    pub(super) async fn shutdown(&mut self, ctx: &PluginStop) -> PluginResult {
        let auth = self.auth.shutdown(ctx.clone()).await;
        let session = self.session.shutdown(ctx.clone()).await;
        auth.and(session)
    }
}
