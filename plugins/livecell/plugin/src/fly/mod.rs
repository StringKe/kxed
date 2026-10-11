mod audit;
mod call_failure;
mod config;
#[cfg(feature = "fly-database")]
mod database;
pub(crate) mod http;
mod proxy_notice;
mod public_paths;
mod session;
#[cfg(test)]
mod tests;

pub use audit::FlyRecordAudit;
pub use call_failure::resource_error_of;
pub use config::FlyAccountConfig;
pub use session::FlyAccounts;

use kxed_core::plugin::{
    HttpStage, Plugin, PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::ProcessLocalUse;
use kxed_plugin_auth::{AnonymousPaths, AuthCapability, AuthGuards};
use kxed_plugin_session::SessionCapability;
use std::sync::Arc;

/// 没有 `fly-database` feature 时 `stores` 只能是 `None`。
#[cfg(not(feature = "fly-database"))]
mod database {
    use kxed_core::plugin::{
        PluginBuild, PluginDeclaration, PluginResult, PluginRun, PluginStop, ProcessLocalProbe,
    };
    use kxed_core::ProcessLocalUse;

    pub(super) enum Stores {}

    impl Stores {
        pub(super) fn declare(&self, _: &mut PluginDeclaration) {
            match *self {}
        }
        pub(super) fn build(&mut self, _: &mut PluginBuild) -> PluginResult {
            match *self {}
        }
        pub(super) fn check_config(&self, _: &ProcessLocalProbe) -> PluginResult {
            match *self {}
        }
        pub(super) fn process_local_surfaces(
            &self,
            _: &ProcessLocalProbe,
        ) -> PluginResult<Vec<ProcessLocalUse>> {
            match *self {}
        }
        pub(super) async fn start(&mut self, _: &PluginRun) -> PluginResult {
            match *self {}
        }
        pub(super) async fn ready(&mut self, _: &PluginRun) -> PluginResult {
            match *self {}
        }
        pub(super) async fn begin_drain(&mut self, _: &PluginStop) -> PluginResult {
            match *self {}
        }
        pub(super) async fn drain(&mut self, _: &PluginStop) -> PluginResult {
            match *self {}
        }
        pub(super) async fn shutdown(&mut self, _: &PluginStop) -> PluginResult {
            match *self {}
        }
    }
}

pub struct FlyAccountPlugin {
    accounts: Arc<FlyAccounts>,
    stores: Option<database::Stores>,
    /// `new` 构造的实例上调用了只对 `database` 生效的 builder，`check_config` 据此 fail-closed。
    unforwarded: Option<&'static str>,
}

impl FlyAccountPlugin {
    /// 只注册账户路由，`SessionPlugin` 与带 session 的 `AuthPlugin` 由应用另行注册。
    pub fn new(accounts: Arc<FlyAccounts>) -> Self {
        Self {
            accounts,
            stores: None,
            unforwarded: None,
        }
    }

    /// 同时承担 `SessionPlugin` 与 `AuthPlugin`：认证记录与 session 存进 `SeaOrmPlugin` 连接的库，start 时建表，
    /// 审计 id 列按 `audit.actor_id_type`，认证记录的 namespace 是账户所属 guard 的名字。
    #[cfg(feature = "fly-database")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-database")))]
    pub fn database(accounts: Arc<FlyAccounts>) -> Self {
        Self {
            stores: Some(database::Stores::new(&accounts)),
            accounts,
            unforwarded: None,
        }
    }

    /// 同 `AuthPlugin::with_access`，作用于 Fly 账户登录的 guard；只对 [`Self::database`] 生效。
    #[cfg(feature = "fly-database")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-database")))]
    pub fn with_access(mut self, access: Arc<dyn kxed_core::access::GuardAccess>) -> Self {
        match &mut self.stores {
            Some(stores) => stores.with_access(access),
            None => self.unforwarded = Some("with_access"),
        }
        self
    }

    /// 同 `AuthPlugin::guard`，追加 Fly 账户之外的用户体系，例如 `auth.jwt.guard` 指向的 API guard；只对 [`Self::database`] 生效。
    #[cfg(feature = "fly-database")]
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-database")))]
    pub fn guard(mut self, guard: kxed_plugin_auth::AuthGuard) -> Self {
        match &mut self.stores {
            Some(stores) => stores.guard(guard),
            None => self.unforwarded = Some("guard"),
        }
        self
    }
}

impl Plugin for FlyAccountPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        match &self.stores {
            Some(stores) => stores.declare(dependencies),
            None => {
                dependencies.require_capability::<SessionCapability>();
                dependencies.require_capability::<AuthCapability>();
            }
        }
        #[cfg(feature = "security")]
        dependencies.after::<kxed_plugin_security::SecurityPlugin>();
    }

    /// `database` 构造的实例内含 Session 与 Auth，`session`、`auth` section 由它读取。`new` 时应用另行注册这两个 plugin，多列不改变结论。
    #[cfg(feature = "fly-database")]
    fn embedded_plugins() -> Vec<kxed_core::plugin::PluginId> {
        database::Stores::embedded()
    }

    /// 按精确路径登记 Fly 自己挂载的账户路由（它们自行校验 session），账户路由之下与前缀下应用的路由仍按 `auth.default_policy` 判定。
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        if let Some(stores) = &mut self.stores {
            stores.build(context)?;
        }
        let paths = context
            .require_state::<AnonymousPaths>()
            .map_err(|_| "Fly accounts require AuthPlugin to provide AuthCapability")?;
        self.accounts
            .route_paths()
            .try_for_each(|path| paths.register_exact(&path))
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        config::check_session_cookie(probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if let Some(method) = self.unforwarded {
            return Err(format!("FlyAccountPlugin::{method} only configures the AuthPlugin inside FlyAccountPlugin::database; with FlyAccountPlugin::new, call {method} on the AuthPlugin you register").into());
        }
        if let Some(stores) = &self.stores {
            stores.check_config(probe)?;
        }
        public_paths::check(&self.accounts, probe)
    }

    fn process_local_surfaces(
        &self,
        probe: &ProcessLocalProbe,
    ) -> PluginResult<Vec<ProcessLocalUse>> {
        match &self.stores {
            Some(stores) => stores.process_local_surfaces(probe),
            None => Ok(Vec::new()),
        }
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        self.check_config(&context.process_local_probe()?)?;
        if let Some(stores) = &mut self.stores {
            stores.start(&context).await?;
        }
        let config = context.config::<FlyAccountConfig>()?;
        let guards = context.require_state::<AuthGuards>()?;
        let guard = self
            .accounts
            .guard()
            .unwrap_or_else(|| guards.default_guard());
        let sessions = guards
            .get(guard.as_str())
            .cloned()
            .filter(|sessions| sessions.supports_sessions());
        let Some(sessions) = sessions else {
            return Err(format!(
                "Fly accounts require AuthPlugin session authentication on guard `{guard}`"
            )
            .into());
        };
        let state = context.app_state();
        let trusts_forwarded = config.trusted_proxy.resolve(&state);
        proxy_notice::warn_if_login_source_is_undeclared(config.trusted_proxy, &state);
        let livecell = context.config::<crate::LivecellSection>()?;
        let csp = crate::hardening::csp_layer(&livecell)?;
        self.accounts
            .install(sessions, config.clone(), trusts_forwarded)?;
        if let Err(error) = context.provide(self.accounts.as_ref().clone()) {
            self.accounts
                .uninstall()
                .map_err(|error| error.to_string())?;
            return Err(error);
        }
        let router = http::router(self.accounts.clone(), config.max_form_bytes).layer(csp);
        let result = context.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.merge_main(router)
        });
        if result.is_err() {
            self.accounts
                .uninstall()
                .map_err(|error| error.to_string())?;
        }
        result
    }

    async fn ready(&mut self, context: PluginRun) -> PluginResult {
        match &mut self.stores {
            Some(stores) => stores.ready(&context).await,
            None => Ok(()),
        }
    }

    async fn begin_drain(&mut self, context: PluginStop) -> PluginResult {
        match &mut self.stores {
            Some(stores) => stores.begin_drain(&context).await,
            None => Ok(()),
        }
    }

    async fn drain(&mut self, context: PluginStop) -> PluginResult {
        match &mut self.stores {
            Some(stores) => stores.drain(&context).await,
            None => Ok(()),
        }
    }

    async fn shutdown(&mut self, context: PluginStop) -> PluginResult {
        let accounts: PluginResult = self
            .accounts
            .uninstall()
            .map_err(|error| error.to_string().into());
        match &mut self.stores {
            Some(stores) => accounts.and(stores.shutdown(&context).await),
            None => accounts,
        }
    }
}
