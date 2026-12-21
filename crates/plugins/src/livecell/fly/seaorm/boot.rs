//! `FlyAccountPlugin` 挂载 SeaORM 扩展时的 `declare`、`check_config` 与 `start` 收尾辅助。

#[cfg(feature = "seaorm-migration")]
use super::publish_migrations;
use super::{install_service, totp_vault, FlyPanels, Panels, SeaOrmBootConfig};
use crate::identity::IdentityHandle;
use crate::livecell::fly::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts, SeaOrmAuditLog};
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    PluginDeclaration, PluginError, PluginResult, PluginRun, ProcessLocalProbe,
};
use kxed_core::AppCtx;
use kxed_livecell::fly::ops::{QueueAdmin, RequestLog};
use kxed_livecell::fly::PanelNotificationSource;
use std::sync::Arc;

pub(in crate::livecell::fly) fn declare_seaorm(
    #[cfg_attr(not(feature = "seaorm-migration"), allow(unused_variables))] cfg: &SeaOrmBootConfig,
    dependencies: &mut PluginDeclaration,
) {
    dependencies.after_capability::<crate::seaorm::DatabaseCapability>();
    #[cfg(feature = "auth-redis")]
    dependencies.after_capability::<crate::redis::RedisCapability>();
    #[cfg(feature = "auth-sync")]
    dependencies.after_capability::<crate::mesh::MeshCapability>();
    #[cfg(feature = "seaorm-migration")]
    publish_migrations(
        dependencies,
        cfg.account_tables.as_ref(),
        (cfg.audit_store.is_none() || cfg.export_audit || cfg.audit_log)
            .then(|| cfg.audit_tables.clone().unwrap_or_default()),
    );
}

pub(in crate::livecell::fly) fn check_seaorm_config(
    cfg: &SeaOrmBootConfig,
    probe: &ProcessLocalProbe,
) -> PluginResult {
    if !probe.has_capability::<crate::seaorm::DatabaseCapability>()
        && !probe.is_registered::<crate::seaorm::SeaOrmPlugin>()
    {
        return Err(PluginError::message(
            "FlyAccountPlugin::seaorm and FlyAccountPlugin::database require SeaOrmPlugin: register SeaOrmPlugin and set database.url; through kxed this needs `livecell-fly-seaorm` together with any `seaorm-*` feature, because `livecell-fly-seaorm` alone does not export kxed::plugins::seaorm",
        ));
    }
    if cfg.enforce_database_session_backend {
        super::super::database_session::check_database_session_backend(probe)?;
    }
    if cfg.account_tables.is_some() {
        totp_vault(
            &*probe.config::<FlyAccountConfig>()?,
            &*probe.config::<kxed_core::crypto::AppConfig>()?,
        )?;
    }
    Ok(())
}

pub(in crate::livecell::fly) async fn start_account_layer(
    plugin: &mut FlyAccountPlugin,
    context: &PluginRun,
) -> PluginResult<Option<IdentityHandle>> {
    let Some(tables) = plugin
        .seaorm
        .as_ref()
        .and_then(|cfg| cfg.account_tables.clone())
    else {
        return Ok(None);
    };
    let handle = install_service(&plugin.accounts, context, tables).await?;
    Ok(Some(handle))
}

pub(in crate::livecell::fly) async fn install_passkeys(
    plugin: &mut FlyAccountPlugin,
    context: &PluginRun,
    installed_identity: Option<IdentityHandle>,
) -> PluginResult {
    let accounts = plugin.accounts.clone();
    let Some((passkey_config, passkey_tables)) = plugin.seaorm.as_ref().and_then(|cfg| {
        cfg.passkey_config
            .clone()
            .map(|config| (config, cfg.passkey_tables.clone()))
    }) else {
        return Ok(());
    };
    if let Some(handle) = installed_identity {
        let store = crate::identity::factors::IdentityPasskeyStore::new(handle.store().clone());
        return accounts
            .install_passkeys(passkey_config, crate::auth::SharedPasskeyStore::new(store))
            .map_err(|err| PluginError::config(err.to_string()));
    }
    let db = context
        .require_state::<sea_orm::DatabaseConnection>()
        .map_err(|_| {
            PluginError::config("Passkey SQL store requires SeaOrmPlugin DatabaseConnection")
        })?;
    let tables = passkey_tables.unwrap_or_default();
    let store = crate::auth::SqlPasskeyStore::new_with_tables(db.as_ref().clone(), tables)
        .map_err(|err| PluginError::config(err.to_string()))?;
    if !CommandProcess::is_active(&context.app_state()) {
        store
            .ensure_schema()
            .await
            .map_err(|err| PluginError::message(err.to_string()))?;
    }
    accounts
        .install_passkeys(passkey_config, crate::auth::SharedPasskeyStore::new(store))
        .map_err(|err| PluginError::config(err.to_string()))
}

pub(in crate::livecell::fly) async fn finish_start(
    plugin: &mut FlyAccountPlugin,
    context: &PluginRun,
) -> PluginResult {
    let transfers = plugin.transfer_slot();
    let accounts = plugin.accounts.clone();
    let Some(cfg) = plugin.seaorm.as_mut() else {
        return Ok(());
    };
    if let Some(tables) = cfg.audit_tables.clone() {
        tables.validate().map_err(PluginError::config)?;
        if context
            .app_state()
            .get::<crate::seaorm::audit::history::AuditTables>()
            .is_none()
        {
            context.provide(tables)?;
        }
    }
    if let Some(store) = cfg.audit_store.clone() {
        if context
            .app_state()
            .get::<Arc<dyn crate::seaorm::audit::history::AuditLogStore>>()
            .is_none()
        {
            context.provide(store)?;
        }
    }
    SeaOrmAuditLog::install_default(context)?;
    if let Some(panels) = cfg.panels.take() {
        let export_audit = cfg.export_audit;
        register_panels(panels, &accounts, context, &transfers, export_audit).await?;
    }
    Ok(())
}

/// 回调失败让 start 失败，已启动的 Session、Auth 与账户路由按回滚收尾。
async fn register_panels(
    panels: Panels,
    accounts: &Arc<FlyAccounts>,
    context: &PluginRun,
    transfers: &super::super::export::TransferSlot,
    export_audit: bool,
) -> PluginResult {
    let connection = context.require_state::<DatabaseConnection>()?;
    let state = context.app_state();
    let app_ctx = AppCtx::new(state.clone());
    let notifications = state.get::<Arc<dyn PanelNotificationSource>>();
    let queue_admin = state.get::<Arc<dyn QueueAdmin>>();
    let request_log = state.get::<Arc<dyn RequestLog>>();
    let ready = FlyPanels {
        accounts: accounts.clone(),
        connection: (*connection).clone(),
        ctx: app_ctx.clone(),
        notifications: notifications.map(|source| (*source).clone()),
        queue_admin: queue_admin.map(|admin| (*admin).clone()),
        request_log: request_log.map(|log| (*log).clone()),
    };
    let audit = export_audit.then(|| (*connection).clone());
    let shell_accounts = accounts.clone();
    super::super::export::collect(context, transfers, audit, || {
        let (result, shells) = kxed_livecell::fly::collect_shells(|| {
            panels(ready, app_ctx)
                .map_err(|error| PluginError::message(format!("Fly panels: {error}")))
        });
        if result.is_ok() {
            shell_accounts.register_panel_shells(shells);
        }
        result
    })
    .await
}
