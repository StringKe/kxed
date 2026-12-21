//! `FlyAccountPlugin::seaorm` 统一四表身份内核装配：
//! start 时用 `SeaOrmPlugin` 连接与密钥环构造 `SqlIdentityStore` + `IdentityService` + `TenancyService` + [`FlyIdentityService`]，
//! 并交给 `with_panels` 回调注册 Panel 与业务 Resource。

pub(super) mod boot;
mod membership_hook;

use super::audit_log::SeaOrmAuditLog;
use super::config::TOTP_KEY_RULE;
use super::identity_service::{fly_identity_config, identity_tables_from, FlyIdentityService};
use super::TotpVault;
use super::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use crate::auth::{AuthGuards, CedarAuthorizer};
use crate::identity::store::sql::IdentitySchemaOptions;
use crate::identity::{IdentityHandle, IdentityService, SqlIdentityStore, TenancyService};
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::command::CommandProcess;
use kxed_core::crypto::{AppConfig, AppKey, AppKeyRing, MIN_APP_KEY_BYTES};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::{AppCtx, ExposeSecret, SecretString};
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::fly::ops::{AuditLogSource, QueueAdmin, RequestLog};
use kxed_livecell::fly::seaorm::AccountTables;
use kxed_livecell::fly::PanelNotificationSource;
use membership_hook::EntityStoreMembershipHook;
use std::sync::Arc;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub(super) type Panels = Box<dyn FnOnce(FlyPanels, AppCtx) -> Result<(), BoxError> + Send>;

/// 由 [`FlyDatabaseAccountPlugin`] 展开注册至顶层 [`FlyAccountPlugin`] 时携带的 SeaORM 启动选项。
pub(in crate::livecell::fly) struct SeaOrmBootConfig {
    pub(in crate::livecell::fly) enforce_database_session_backend: bool,
    pub(in crate::livecell::fly) account_tables: Option<AccountTables>,
    pub(in crate::livecell::fly) panels: Option<Panels>,
    pub(in crate::livecell::fly) export_audit: bool,
    #[cfg_attr(not(feature = "seaorm-migration"), allow(dead_code))]
    pub(in crate::livecell::fly) audit_log: bool,
    pub(in crate::livecell::fly) audit_tables: Option<crate::seaorm::audit::history::AuditTables>,
    pub(in crate::livecell::fly) audit_store:
        Option<Arc<dyn crate::seaorm::audit::history::AuditLogStore>>,
    pub(in crate::livecell::fly) passkey_config: Option<crate::auth::PasskeyConfig>,
    pub(in crate::livecell::fly) passkey_tables: Option<crate::auth::PasskeyTables>,
}

/// `with_panels` / `with_panels_ctx` 回调拿到的已就绪依赖：账户句柄交给 `Panel::new` 的 access 参数，连接交给业务 Resource 的 store。
pub struct FlyPanels {
    accounts: Arc<FlyAccounts>,
    connection: DatabaseConnection,
    ctx: AppCtx,
    notifications: Option<Arc<dyn PanelNotificationSource>>,
    queue_admin: Option<Arc<dyn QueueAdmin>>,
    request_log: Option<Arc<dyn RequestLog>>,
}

impl FlyPanels {
    /// 队列页与死信页的数据面，交给 `ops::QueuesResource::new` 与 `ops::DeadLettersResource::new`。
    pub fn queue_admin(&self) -> Option<Arc<dyn QueueAdmin>> {
        self.queue_admin.clone()
    }

    /// 请求记录页的数据面，交给 `ops::RequestsResource::new`。
    pub fn request_log(&self) -> Option<Arc<dyn RequestLog>> {
        self.request_log.clone()
    }

    /// 站内信的通知中心数据面，交给 `Panel::database_notifications`。
    pub fn notifications(&self) -> Option<Arc<dyn PanelNotificationSource>> {
        self.notifications.clone()
    }

    /// 返回 `ops::AuditLogResource` 使用的只读审计日志。
    pub fn audit_log(&self) -> Arc<dyn AuditLogSource> {
        if let Some(source) = self.ctx.state::<Arc<dyn AuditLogSource>>() {
            return (*source).clone();
        }
        if let Some(store) = self
            .ctx
            .state::<Arc<dyn crate::seaorm::audit::history::AuditLogStore>>()
        {
            return Arc::new(SeaOrmAuditLog::with_store((*store).clone()));
        }
        if let Some(tables) = self
            .ctx
            .state::<crate::seaorm::audit::history::AuditTables>()
        {
            return Arc::new(SeaOrmAuditLog::with_tables(
                self.connection.clone(),
                (*tables).clone(),
            ));
        }
        Arc::new(SeaOrmAuditLog::new(self.connection.clone()))
    }

    /// 账户句柄，`Panel::new` 的 access 参数与业务 service 判定成员角色都用它。
    pub fn accounts(&self) -> Arc<FlyAccounts> {
        self.accounts.clone()
    }

    /// `SeaOrmPlugin` 发布的连接池，账户表与业务表在同一个库里。
    pub fn connection(&self) -> DatabaseConnection {
        self.connection.clone()
    }

    /// 已就绪的应用上下文，可直接调用 `ctx.db()?`、`ctx.state::<T>()`。
    pub fn ctx(&self) -> &AppCtx {
        &self.ctx
    }

    /// 返回按 `[fly]` 配置构造的业务时区切换器（未显式配置时退回默认切换器）。
    pub fn timezone_switcher(&self) -> kxed_livecell::fly::TimezoneSwitcher {
        self.accounts
            .configured_timezone_switcher()
            .unwrap_or_default()
    }
}

impl FlyAccountPlugin {
    /// 用唯一四表统一身份内核（`IdentityService` + `TenancyExtension`）接好登录、两步验证、租户切换、数据库 session 与成员角色授权；
    /// 返回 [`FlyDatabaseAccountPlugin`]（实现 [`kxed_core::plugin::PluginBundle`]），通过 `App::bundle(...)` 展开为标准顶层插件注册。
    #[cfg_attr(docsrs, doc(cfg(feature = "livecell-fly-seaorm")))]
    pub fn seaorm(
        base: &str,
        home: &str,
        tables: AccountTables,
    ) -> Result<FlyDatabaseAccountPlugin, PluginError> {
        let accounts = Arc::new(FlyAccounts::deferred(base, home)?);
        Ok(FlyDatabaseAccountPlugin::new(
            Self::new(accounts),
            Some(tables),
        ))
    }

    /// 返回 Fly 统一四表身份内核（含租户与成员表）的 SeaORM 迁移列表，可并入应用 `Migrator::migrations()`。
    #[cfg(feature = "seaorm-migration")]
    #[cfg_attr(docsrs, doc(cfg(feature = "seaorm-migration")))]
    pub fn migrations(tables: AccountTables) -> Vec<Box<dyn sea_orm_migration::MigrationTrait>> {
        super::identity_service::identity_migrations_for(&tables)
    }
}

#[cfg(feature = "seaorm-migration")]
pub(super) fn publish_migrations(
    declaration: &mut kxed_core::plugin::PluginDeclaration,
    account_tables: Option<&AccountTables>,
    audit_tables: Option<crate::seaorm::audit::history::AuditTables>,
) {
    if let Some(tables) = account_tables.cloned() {
        declaration.publish(crate::seaorm::PluginMigrations::new(
            "fly_accounts",
            crate::seaorm::PRIORITY_ACCOUNTS,
            move || super::identity_service::identity_migrations_for(&tables),
        ));
    }
    if let Some(tables) = audit_tables {
        declaration.publish(crate::seaorm::PluginMigrations::new(
            "fly_accounts",
            crate::seaorm::PRIORITY_AUDIT,
            move || crate::seaorm::audit::history::history_migrations_with(tables.clone()),
        ));
    }
}

/// 预检与 start 同一个判定：显式 `totp_key` 优先，否则用 `app.key`；两者都没有时两处给出同一条报错。
pub(super) fn totp_vault(config: &FlyAccountConfig, app: &AppConfig) -> PluginResult<TotpVault> {
    let keyring = identity_keyring(config, app)?;
    let vault = TotpVault::new(keyring.current().clone());
    Ok(keyring
        .previous()
        .iter()
        .fold(vault, |vault, key| vault.with_previous(key.clone())))
}

/// 解析统一身份内核使用的密钥环：显式 `fly.accounts.totp_key`（含 `previous_totp_keys`）优先，否则沿用 `app.key`。
pub(super) fn identity_keyring(
    config: &FlyAccountConfig,
    app: &AppConfig,
) -> PluginResult<AppKeyRing> {
    let Some(explicit) = &config.totp_key else {
        let mut keys = app.keys();
        let current = keys.next().ok_or_else(|| {
            PluginError::config(
                "FlyAccountPlugin::seaorm needs a key to encrypt TOTP secrets: set app.key (KXED__APP__KEY) or fly.accounts.totp_key (KXED__FLY__ACCOUNTS__TOTP_KEY)",
            )
        })?;
        let previous: Vec<AppKey> = keys.cloned().collect();
        return Ok(AppKeyRing::new(current.clone(), previous));
    };
    let first = expanded(raw_key(explicit)?)?;
    let mut previous = Vec::with_capacity(config.previous_totp_keys.len());
    for prev in &config.previous_totp_keys {
        previous.push(expanded(raw_key(prev)?)?);
    }
    Ok(AppKeyRing::new(first, previous))
}

fn raw_key(secret: &SecretString) -> PluginResult<[u8; 32]> {
    let mut bytes = [0u8; 32];
    const_hex::decode_to_slice(secret.expose_secret(), &mut bytes)
        .map_err(|_| PluginError::config(TOTP_KEY_RULE))?;
    Ok(bytes)
}

fn expanded(key: [u8; 32]) -> PluginResult<AppKey> {
    let mut bytes = [0u8; MIN_APP_KEY_BYTES];
    blake3::Hasher::new_derive_key("kxed fly totp_key 2026")
        .update(&key)
        .finalize_xof()
        .fill(&mut bytes);
    AppKey::from_bytes(&bytes).map_err(|_| PluginError::config(TOTP_KEY_RULE))
}

/// 在 `SeaOrmPlugin` 就绪后构造四表身份存储、`IdentityHandle`、`TenancyService` 与 [`FlyIdentityService`]。
pub(super) async fn install_service(
    accounts: &FlyAccounts,
    context: &PluginRun,
    tables: AccountTables,
) -> PluginResult<IdentityHandle> {
    let config = context.config::<FlyAccountConfig>()?;
    super::dev_login::check_run(context, &config)?;
    let keyring = identity_keyring(&config, &*context.config::<AppConfig>()?)?;
    let connection = context.require_state::<DatabaseConnection>()?;
    let id_tables = identity_tables_from(&tables)?;
    let id_config = fly_identity_config(&tables, &config, accounts.signup_open())?;
    let store = Arc::new(SqlIdentityStore::new(
        (*connection).clone(),
        id_tables.clone(),
    ));
    if !CommandProcess::is_active(&context.app_state()) {
        let opts = IdentitySchemaOptions {
            enable_auth_events_table: false,
            enable_merges_table: false,
            enable_tenancy_tables: true,
            auth_events_tidb_ttl_days: None,
        };
        store
            .ensure_schema(&opts)
            .await
            .map_err(|err| PluginError::message(format!("Fly identity schema: {err}")))?;
    }
    let identity_service = IdentityService::new(store, id_config, keyring)
        .map_err(|err| PluginError::config(format!("Fly identity service: {err}")))?;
    let service_arc = Arc::new(identity_service);
    let handle = IdentityHandle::from_arc(Arc::clone(&service_arc));
    let tenancy = TenancyService::new(handle.clone());
    if context.app_state().get::<IdentityHandle>().is_none() {
        context.provide(service_arc)?;
        context.provide(handle.clone())?;
    }
    if context.app_state().get::<TenancyService>().is_none() {
        context.provide(tenancy.clone())?;
    }
    let realm = handle.config().default_realm.clone();
    let fly_service = FlyIdentityService::new(handle.clone(), realm, Some(tenancy))
        .with_force_password_change_on_reset(config.force_password_change_on_reset)
        .with_sql_context((*connection).clone(), id_tables)
        .await
        .map_err(|error| match error {
            AccountError::Unavailable => PluginError::message(
                "Fly account service: the account table database could not be read; the warn log names the cause",
            ),
            error => PluginError::config(format!("Fly account service: {error}")),
        })?;
    let fly_service = attach_cedar_membership_hook(accounts, context, fly_service).await?;
    accounts
        .provide_service(fly_service)
        .map_err(PluginError::config)?;
    Ok(handle)
}

/// 若应用注册了 Cedar 授权器，自动挂载成员角色实时同步钩子并一次性同步既有活跃成员。
pub(super) async fn attach_cedar_membership_hook(
    accounts: &FlyAccounts,
    context: &PluginRun,
    mut service: FlyIdentityService,
) -> PluginResult<FlyIdentityService> {
    let Some(cedar) = context.app_state().get::<Arc<CedarAuthorizer>>() else {
        return Ok(service);
    };
    let config = context.config::<FlyAccountConfig>()?;
    let guards = context.require_state::<AuthGuards>()?;
    let auth_cfg = context.config::<crate::auth::AuthConfig>()?;
    let guard = accounts
        .guard()
        .unwrap_or_else(|| guards.default_guard())
        .as_str()
        .to_owned();
    let principal_type = accounts
        .configured_principal_type()
        .map(str::to_owned)
        .or_else(|| config.sso.principal_type.clone())
        .or_else(|| auth_cfg.principal_type.clone())
        .or_else(|| cedar.inferred_principal_type(&guard).map(str::to_owned))
        .unwrap_or(guard);
    let tenancy = accounts.resolve_tenancy(config.tenancy);
    let hook = Arc::new(EntityStoreMembershipHook::new(
        principal_type,
        tenancy,
        cedar.store().clone(),
    ));
    service = service.with_membership_hook(hook.clone());
    match service.list_all_memberships().await {
        Ok(rows) => {
            for (user_id, tenant_id, role) in rows {
                hook.grant_role(user_id, &tenant_id, &role, "fly.member.sync")
                    .await;
            }
        }
        Err(_) if CommandProcess::is_active(&context.app_state()) => {
            tracing::debug!(
                target: "kxed::livecell",
                "skipping initial Fly membership sync to Cedar EntityStore in command process"
            );
        }
        Err(error) => {
            tracing::warn!(
                target: "kxed::livecell",
                %error,
                "failed to load initial Fly memberships for Cedar EntityStore sync"
            );
        }
    }
    Ok(service)
}
