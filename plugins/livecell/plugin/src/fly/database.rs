//! `FlyAccountPlugin::database` 在同一个 plugin 里接好 Session 与 Auth：认证记录与 session 存进 `SeaOrmPlugin` 的库，
//! start 时建表，各 hook 按 Session、Auth、Fly 账户的顺序转发，停机与回滚反序。

use super::{FlyAccountPlugin, FlyAccounts};
use kxed_core::access::{GuardAccess, SharedGuardAccess};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginDeclaration, PluginError, PluginId, PluginResult, PluginRun,
    PluginStop, ProcessLocalProbe,
};
use kxed_core::ProcessLocalUse;
use kxed_plugin_auth::{AuthCapability, AuthGuard, AuthPlugin};
use kxed_plugin_session::{SessionBackendKind, SessionConfig, SessionPlugin};
use std::sync::Arc;

/// [`FlyAccountPlugin::database`] 返回的组合 plugin：账户路由加内嵌的 `SessionPlugin` 与 `AuthPlugin`。
/// 内嵌 `AuthPlugin` 的 builder 只在这个类型上，写在 `FlyAccountPlugin::new` 上编译失败。
pub struct FlyDatabaseAccountPlugin {
    routes: FlyAccountPlugin,
    session: SessionPlugin,
    access: Option<SharedGuardAccess>,
    guards: Vec<AuthGuard>,
    auth: AuthPlugin,
}

impl FlyDatabaseAccountPlugin {
    pub(super) fn new(routes: FlyAccountPlugin) -> Self {
        let mut plugin = Self {
            routes,
            session: SessionPlugin::database(),
            access: None,
            guards: Vec::new(),
            auth: AuthPlugin::new(),
        };
        plugin.assemble();
        plugin
    }

    /// 同 `AuthPlugin::with_access`，作用于 Fly 账户登录的 guard。
    pub fn with_access(mut self, access: impl GuardAccess) -> Self {
        self.access = Some(SharedGuardAccess::new(access));
        self.assemble();
        self
    }

    /// 同 `AuthPlugin::guard`，追加 Fly 账户之外的用户体系，例如 `auth.jwt.guard` 指向的 API guard。
    pub fn guard(mut self, guard: AuthGuard) -> Self {
        self.guards.push(guard);
        self.assemble();
        self
    }

    fn accounts(&self) -> &Arc<FlyAccounts> {
        &self.routes.accounts
    }

    /// 账户 guard 已推进 `AuthPlugin` 后无法再改，builder 每次从零件重建，调用顺序因此不影响结果。
    fn assemble(&mut self) {
        let validator = self.accounts().clone();
        let auth = match self.accounts().guard() {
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
}

impl Plugin for FlyDatabaseAccountPlugin {
    /// Auth 的声明要求本 plugin 自己提供的 `SessionCapability`，这里只取 Session 的声明，再补上 Auth 提供的能力。
    fn declare(&self, declaration: &mut PluginDeclaration) {
        self.session.declare(declaration);
        declaration.provide_capability::<AuthCapability>();
        FlyAccountPlugin::declare_after_security(declaration);
    }

    fn routes(
        &self,
        _config: &kxed_core::ConfigRepository,
    ) -> PluginResult<Vec<kxed_core::command::RouteInfo>> {
        Ok(self.routes.route_table())
    }

    /// 内含账户路由、Session 与 Auth：它们的 section 与运维命令都随这个类型出现。
    fn embedded_plugins() -> Vec<PluginId> {
        vec![
            PluginId::of::<FlyAccountPlugin>(),
            PluginId::of::<SessionPlugin>(),
            PluginId::of::<AuthPlugin>(),
        ]
    }

    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        Self::check_type_config(&context.process_local_probe()?)?;
        self.session.build(context)?;
        self.auth.build(context)?;
        self.routes.build(context)
    }

    /// session store 由本 plugin 自带，按类型即可判定；`plugins_with` 下的预检因此与 start 同一结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        if !probe.registered::<kxed_plugin_seaorm::SeaOrmPlugin>() {
            return Err(PluginError::message("FlyAccountPlugin::database requires SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs `livecell-fly-seaorm` together with any `seaorm-*` feature, because `livecell-fly-seaorm` alone does not export kxed::plugins::seaorm"));
        }
        FlyAccountPlugin::check_type_config(probe)?;
        if !matches!(
            probe.config::<SessionConfig>()?.backend,
            SessionBackendKind::Auto | SessionBackendKind::Database
        ) {
            return Err(PluginError::message("FlyAccountPlugin::database stores sessions in the SeaOrmPlugin database, so session.backend must be \"auto\" or \"database\""));
        }
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        self.session.check_config(probe)?;
        self.auth.check_config(probe)?;
        self.routes.check_config(probe)
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        let mut surfaces = self.session.process_local_surfaces(probe)?;
        surfaces.extend(self.auth.process_local_surfaces(probe)?);
        Ok(surfaces)
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        self.check_config(&context.process_local_probe()?)
            .map_err(PluginError::into_config)?;
        self.session.start(context.clone()).await?;
        self.auth.start(context.clone()).await?;
        self.routes.start(context).await
    }

    async fn ready(&mut self, context: PluginRun) -> PluginResult {
        self.session.ready(context.clone()).await?;
        self.auth.ready(context).await
    }

    async fn begin_drain(&mut self, context: PluginStop) -> PluginResult {
        let auth = self.auth.begin_drain(context.clone()).await;
        let session = self.session.begin_drain(context).await;
        auth.and(session)
    }

    async fn drain(&mut self, context: PluginStop) -> PluginResult {
        let auth = self.auth.drain(context.clone()).await;
        let session = self.session.drain(context).await;
        auth.and(session)
    }

    async fn shutdown(&mut self, context: PluginStop) -> PluginResult {
        let routes = self.routes.shutdown(context.clone()).await;
        let auth = self.auth.shutdown(context.clone()).await;
        let session = self.session.shutdown(context).await;
        routes.and(auth).and(session)
    }
}
