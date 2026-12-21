use super::{
    config, dev_login, http, identity_entry, panels, proxy_notice, public_paths, session, sso_csp,
    FlyAccountConfig, FlyAccountPlugin, FlyConfig,
};
use crate::auth::{AnonymousPaths, AuthCapability, AuthGuards};
use crate::session::SessionCapability;
use kxed_core::auth::Authorizer;
use kxed_core::command::RouteInfo;
use kxed_core::plugin::{
    CapabilityHint, HttpStage, Plugin, PluginBuild, PluginCapability, PluginDeclaration,
    PluginError, PluginResult, PluginRun, PluginStop, ProcessLocalProbe,
};
use std::sync::Arc;

/// Fly 账户体系向插件依赖图提供的能力标记，供 `LivecellPlugin` 等下游面向能力排序。
pub struct FlyAccountCapability;

impl PluginCapability for FlyAccountCapability {
    const HINT: Option<CapabilityHint> = Some(CapabilityHint::new(
        "FlyAccountPlugin::new(...)",
        "livecell-fly",
    ));
}

impl FlyAccountPlugin {
    /// start 时合入主路由的账户路由；前缀来自构造参数 `FlyAccounts`，供 `routes` 命令列出。
    pub(crate) fn route_table(&self) -> Vec<RouteInfo> {
        http::route_table(&self.accounts)
    }

    /// 账户路由自身的声明；数据库入口自己提供 Session 与 Auth，不经这里。
    pub(super) fn declare_after_security(_dependencies: &mut PluginDeclaration) {
        #[cfg(any(
            feature = "livecell-security",
            all(feature = "livecell", feature = "security")
        ))]
        _dependencies.after_capability::<crate::security::SecurityCapability>();
    }
}

impl Plugin for FlyAccountPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<FlyAccountCapability>();
        dependencies.require_capability::<SessionCapability>();
        dependencies.require_capability::<AuthCapability>();
        if self.identity_realm.is_some() {
            dependencies.require_capability::<crate::identity::IdentityCapability>();
        }
        dependencies.publish(public_paths::login_page(&self.accounts));
        self.publish_sso_surface(dependencies);
        Self::declare_after_security(dependencies);
        #[cfg(feature = "livecell-fly-seaorm")]
        if let Some(cfg) = &self.seaorm {
            super::seaorm::boot::declare_seaorm(cfg, dependencies);
        }
    }

    fn routes(&self, _config: &kxed_core::ConfigRepository) -> PluginResult<Vec<RouteInfo>> {
        Ok(self.route_table())
    }

    /// 按精确路径登记 Fly 自己挂载的账户路由（它们自行校验 session），账户路由之下与前缀下应用的路由仍按 `auth.default_policy` 判定。
    fn build(&mut self, context: &mut PluginBuild) -> PluginResult {
        let paths = context
            .require_state::<AnonymousPaths>()
            .map_err(|_| "Fly accounts require AuthPlugin to provide AuthCapability")?;
        self.accounts
            .route_paths()
            .try_for_each(|path| paths.register_exact(&path))
    }

    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        config::check_type_config(probe)
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        #[cfg(feature = "livecell-fly-seaorm")]
        if let Some(cfg) = &self.seaorm {
            super::seaorm::boot::check_seaorm_config(cfg, probe)?;
        }
        public_paths::check(&self.accounts, probe)?;
        if let Some(sso) = &self.sso {
            sso.validate_for_environment(probe.environment())
                .map_err(PluginError::config)?;
        }
        self.accounts
            .check_registration()
            .map_err(PluginError::config)
    }

    async fn start(&mut self, context: PluginRun) -> PluginResult {
        self.accounts
            .check_registration()
            .map_err(PluginError::config)?;
        #[cfg(feature = "livecell-fly-seaorm")]
        let installed_identity = super::seaorm::boot::start_account_layer(self, &context).await?;
        if let Some(realm) = self.identity_realm.clone() {
            identity_entry::install_deferred_identity_realm(&self.accounts, &context, &realm)
                .await?;
        }
        #[cfg(feature = "livecell-fly-seaorm")]
        super::seaorm::boot::install_passkeys(self, &context, installed_identity).await?;

        let config = context.config::<FlyAccountConfig>()?;
        let dev_login = dev_login::check_run(&context, &config)?;
        let fly_config = context.config::<FlyConfig>()?;
        let guards = context.require_state::<AuthGuards>()?;
        let guard = self
            .accounts
            .guard()
            .unwrap_or_else(|| guards.default_guard());
        let sessions = guards
            .get(guard.as_str())
            .cloned()
            .filter(|s| s.supports_sessions())
            .ok_or_else(|| {
                PluginError::config(format!(
                    "Fly accounts require AuthPlugin session authentication on guard `{guard}`"
                ))
            })?;
        let service = self.accounts.service().map_err(|error| error.to_string())?;
        proxy_notice::warn_if_login_source_is_undeclared(&context.app_state());
        let livecell = context.config::<crate::livecell::LivecellConfig>()?;
        let sso = self.sso.clone().unwrap_or_else(|| config.sso.clone());
        let env_name = context.config_repository()?.environment().to_owned();
        sso.validate_for_environment(&env_name)
            .map_err(PluginError::config)?;
        let csp = sso_csp::csp_layer(&livecell, &sso)?;
        let form_action_sso = sso.clone();
        let runtime = context
            .app_state()
            .get::<crate::livecell::LivecellRuntime>();
        let token_lifetime = context
            .config::<crate::auth::AuthConfig>()?
            .stateful_of(guard.as_str())
            .token_lifetime;
        let installed_sso = session::install_sso(
            &context,
            &self.accounts,
            &sso,
            sessions.clone(),
            self.shared_session_store,
            &mut self.cookie_fallback,
        )?;
        if let (Some(sso), Some(spoke)) = (
            &installed_sso.stateless_sso,
            context.app_state().get::<crate::auth::AuthSyncSpoke>(),
        ) {
            sso.follow_full_snapshots(&spoke);
        }
        let (stateless_sso, principal_type, spoke_shared_store, cookie_session_backend) = (
            installed_sso.stateless_sso,
            installed_sso.principal_type,
            installed_sso.spoke_shared_store,
            installed_sso.cookie_session_backend,
        );
        let state = context.app_state();
        let authorizer = state.get::<Arc<dyn Authorizer>>().map(|a| Arc::clone(&*a));
        let app_slug = context
            .config::<kxed_core::crypto::AppConfig>()
            .ok()
            .and_then(|cfg| cfg.slug().map(str::to_owned));
        if let Some(reason) = &self.accounts.token_issuance_paused {
            let _ = self.accounts.installed_token_pause.set(Arc::clone(reason));
        }
        self.accounts.install(session::Installed {
            auth: sessions,
            tenancy: self.accounts.resolve_tenancy(config.tenancy),
            config: config.clone(),
            dev_login,
            fly_config,
            sso,
            stateless_sso,
            spoke_shared_store,
            cookie_session_backend,
            token_lifetime,
            runtime,
            layout: state
                .get::<crate::livecell::assets::StaticLayout>()
                .map(|layout| layout.0.clone()),
            #[cfg(feature = "livecell-fly-seaorm")]
            impersonation: authorizer.is_some(),
            authorizer,
            app_slug,
            principal_type,
            audit_actor_type: self.accounts.audit_actor_type.clone(),
            api_tokens_enabled: self.accounts.api_tokens_enabled(),
            app_launcher_url: self.accounts.app_launcher_url.clone(),
        })?;
        if let Err(error) = context.provide(self.accounts.as_ref().clone()) {
            self.accounts.uninstall().map_err(|e| e.to_string())?;
            return Err(error);
        }
        let admin_hosts = state
            .get::<crate::livecell::http::AdminHosts>()
            .map(|hosts| (*hosts).clone())
            .unwrap_or_default();
        let router = sso_csp::scope_to_admin_hosts(
            http::router(self.accounts.clone(), config.max_form_bytes).layer(csp),
            admin_hosts.clone(),
        );
        let session_cfg = context.config::<crate::session::SessionConfig>()?;
        let app_cfg = context.config::<kxed_core::crypto::AppConfig>()?;
        let explicit_secure = context
            .process_local_probe()?
            .configured("session.cookie.secure")?;
        let cookie_clear = http::session_redirect::SessionCookieClearSpec::from_config(
            &session_cfg.cookie,
            session_cfg
                .cookie
                .effective_secure(explicit_secure, &app_cfg),
        );
        let accounts_for_redirect = self.accounts.clone();
        let transfers = self.transfers.clone();
        let result = context
            .http_transform(HttpStage::ApplicationHooks, move |graphs| {
                let merged = match transfers.lock().ok().and_then(|mut slot| slot.take()) {
                    Some(extra) => router.merge(extra),
                    None => router,
                };
                graphs
                    .merge_main(merged)
                    .map_main(|m| {
                        sso_csp::apply_form_action_middleware(
                            m,
                            &form_action_sso,
                            admin_hosts.clone(),
                        )
                    })
                    .map_main(move |m| {
                        http::session_redirect::apply(
                            m,
                            accounts_for_redirect,
                            cookie_clear,
                            admin_hosts,
                        )
                    })
            })
            .and_then(|()| {
                service.set_guard(guard.as_str()).then_some(()).ok_or_else(|| {
                    PluginError::config(format!("the Fly account service is already bound to another guard than `{guard}`; FlyAccounts binds it at start, so give each FlyAccounts its own service"))
                })
            });
        if let Err(error) = result {
            self.accounts.uninstall().map_err(|e| e.to_string())?;
            return Err(error);
        }
        self.accounts.ensure_default_tenant_on_start().await;
        self.accounts.install_auto_mesh_iam(&context.app_state());
        self.bound_guard = Some(guard.to_string());
        if let Some(register) = self.panels_ctx.take() {
            if let Err(error) = panels::run_panels_ctx(self, register, &context).await {
                self.rollback_start();
                return Err(error);
            }
        }
        #[cfg(feature = "livecell-fly-seaorm")]
        if let Err(error) = super::seaorm::boot::finish_start(self, &context).await {
            self.rollback_start();
            return Err(error);
        }
        Ok(())
    }

    async fn shutdown(&mut self, _context: PluginStop) -> PluginResult {
        if let Some(fallback) = self.cookie_fallback.take() {
            fallback.clear();
        }
        let uninstalled = self.accounts.uninstall();
        let released = self.bound_guard.take().map_or(Ok(()), |g| {
            self.accounts.service().map(|s| s.clear_guard(&g))
        });
        uninstalled.and(released).map_err(|e| e.to_string().into())
    }
}

impl FlyAccountPlugin {
    fn rollback_start(&mut self) {
        let _ = self.accounts.uninstall();
        if let Some(guard) = self.bound_guard.take() {
            if let Ok(service) = self.accounts.service() {
                service.clear_guard(&guard);
            }
        }
    }
}
