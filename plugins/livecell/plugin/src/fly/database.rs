//! `FlyAccountPlugin::database` 在同一个 plugin 里接好 Session 与 Auth：认证记录与 session 存进 `SeaOrmPlugin` 的库，
//! start 时建表，各 hook 按 Session、Auth、Fly 账户的顺序转发，停机与回滚反序。

use super::FlyAccounts;
use kxed_core::access::GuardAccess;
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
    accounts: Arc<FlyAccounts>,
    access: Option<Arc<dyn GuardAccess>>,
    guards: Vec<AuthGuard>,
    auth: AuthPlugin,
}

impl Stores {
    pub(super) fn new(accounts: &Arc<FlyAccounts>) -> Self {
        let mut stores = Self {
            session: SessionPlugin::database(),
            accounts: accounts.clone(),
            access: None,
            guards: Vec::new(),
            auth: AuthPlugin::new(),
        };
        stores.assemble();
        stores
    }

    pub(super) fn with_access(&mut self, access: Arc<dyn GuardAccess>) {
        self.access = Some(access);
        self.assemble();
    }

    pub(super) fn guard(&mut self, guard: AuthGuard) {
        self.guards.push(guard);
        self.assemble();
    }

    /// 账户 guard 已推进 `AuthPlugin` 后无法再改，builder 每次从零件重建，调用顺序因此不影响结果。
    fn assemble(&mut self) {
        let validator = self.accounts.clone();
        let auth = match self.accounts.guard() {
            None => {
                let auth = AuthPlugin::new().with_database(validator).with_sessions();
                match &self.access {
                    Some(access) => auth.with_access(access.clone()),
                    None => auth,
                }
            }
            Some(name) => {
                let account = AuthGuard::from(name.clone())
                    .with_database(validator)
                    .with_sessions();
                AuthPlugin::new().guard(match &self.access {
                    Some(access) => account.with_access(access.clone()),
                    None => account,
                })
            }
        };
        self.auth = self.guards.iter().cloned().fold(auth, AuthPlugin::guard);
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
