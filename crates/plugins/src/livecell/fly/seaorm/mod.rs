//! `FlyAccountPlugin::seaorm` 一个入口接好 Fly 账户：start 时用 `SeaOrmPlugin` 已发布的连接与 TOTP 加密密钥（`fly.accounts.totp_key`，缺省用 `app.key`）构造 `SeaOrmAccountService`，再交给 `with_panels` 回调注册 Panel 与业务 Resource。

mod membership_hook;

use super::audit_log::SeaOrmAuditLog;
use super::config::TOTP_KEY_RULE;
use super::TotpVault;
use super::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use crate::auth::{AuthGuards, CedarAuthorizer};
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::command::CommandProcess;
use kxed_core::crypto::{AppConfig, AppKey, MIN_APP_KEY_BYTES};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::{AppCtx, ExposeSecret, SecretString};
use kxed_livecell::fly::account::AccountError;
use kxed_livecell::fly::ops::{AuditLogSource, QueueAdmin, RequestLog};
use kxed_livecell::fly::seaorm::{AccountTables, SeaOrmAccountService};
use kxed_livecell::fly::PanelNotificationSource;
use membership_hook::EntityStoreMembershipHook;
use std::sync::Arc;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub(super) type Panels = Box<dyn FnOnce(FlyPanels, AppCtx) -> Result<(), BoxError> + Send>;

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
    /// 队列页与死信页的数据面，交给 `ops::QueuesResource::new` 与 `ops::DeadLettersResource::new`；kxed facade 开 `livecell-fly` 时才有。
    pub fn queue_admin(&self) -> Option<Arc<dyn QueueAdmin>> {
        self.queue_admin.clone()
    }

    /// 请求记录页的数据面，交给 `ops::RequestsResource::new`；kxed facade 开 `inspect` 且 `InspectPlugin` 开启记录时才有。
    pub fn request_log(&self) -> Option<Arc<dyn RequestLog>> {
        self.request_log.clone()
    }

    /// 站内信的通知中心数据面，交给 `Panel::database_notifications`；kxed facade 同时开 `livecell-fly` 与 `notify` 时才有。
    pub fn notifications(&self) -> Option<Arc<dyn PanelNotificationSource>> {
        self.notifications.clone()
    }

    /// 返回 `ops::AuditLogResource` 使用的只读审计日志。优先读取 `AppState` 中的 [`AuditLogSource`]，
    /// 其次使用 [`AuditLogStore`](crate::seaorm::audit::AuditLogStore)。
    /// 两者都未注入时，根据 [`AuditTables`](crate::seaorm::audit::AuditTables) 或默认表名查询数据库。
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

    /// 已就绪的应用上下文，可直接调用 `ctx.db()?`、`ctx.state::<T>()`，避免跨插件生命周期偷渡状态。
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
    /// 用 SeaORM 账户脚手架表接好登录、两步验证、租户切换、数据库 session 与成员角色授权；
    /// 必须显式传入 `tables: AccountTables`（无默认 `fly_*` 表名），并自动发布账户表 `PluginMigrations` 供 `SeaOrmPlugin` 聚合迁移。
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
            move || SeaOrmAccountService::migrations(tables.clone()),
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
    let Some(explicit) = &config.totp_key else {
        let mut keys = app.keys();
        let current = keys.next().ok_or_else(|| {
            PluginError::config(
                "FlyAccountPlugin::seaorm needs a key to encrypt TOTP secrets: set app.key (KXED__APP__KEY) or fly.accounts.totp_key (KXED__FLY__ACCOUNTS__TOTP_KEY)",
            )
        })?;
        let vault = TotpVault::new(current.clone());
        return Ok(keys.fold(vault, |vault, key| vault.with_previous(key.clone())));
    };
    let first = raw_key(explicit)?;
    let mut vault = TotpVault::new(expanded(first)?);
    for previous in &config.previous_totp_keys {
        let bytes = raw_key(previous)?;
        vault = vault.with_previous(expanded(bytes)?);
    }
    Ok(vault)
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

/// 连接只在 `SeaOrmPlugin` start 之后存在，所以 service 在这里才构造；JSON 两步登录的 `FlyTwoFactor` 每次从账户句柄取它，argon2 的并发名额（缺省至多 8）对网页登录与 JSON 登录合计。
pub(super) async fn install_service(
    accounts: &FlyAccounts,
    context: &PluginRun,
    tables: AccountTables,
) -> PluginResult {
    let config = context.config::<FlyAccountConfig>()?;
    super::dev_login::check_run(context, &config)?;
    let vault = totp_vault(&config, &*context.config::<AppConfig>()?)?;
    let connection = context.require_state::<DatabaseConnection>()?;
    let mut service = SeaOrmAccountService::new(
        (*connection).clone(),
        vault,
        config.totp_issuer.clone(),
        tables,
    )
    .await
        .map_err(|error| match error {
            AccountError::Unavailable => PluginError::message("Fly account service: the account table database could not be read; the warn log names the cause"),
            error => PluginError::config(format!("Fly account service: {error}")),
        })?
        .with_force_password_change_on_reset(config.force_password_change_on_reset);
    if let Some(min_chars) = config.min_password_chars {
        service = service.with_min_password_chars(min_chars);
    }
    if let Some(cedar) = context.app_state().get::<Arc<CedarAuthorizer>>() {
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
    }
    accounts
        .provide_service(service)
        .map_err(PluginError::config)
}

/// 回调失败让 start 失败，已启动的 Session、Auth 与账户路由按回滚收尾。
pub(super) async fn register_panels(
    panels: Panels,
    accounts: &Arc<FlyAccounts>,
    context: &PluginRun,
    transfers: &super::export::TransferSlot,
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
    super::export::collect(context, transfers, audit, || {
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
