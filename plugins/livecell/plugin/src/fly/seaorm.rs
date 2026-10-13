//! `FlyAccountPlugin::seaorm` 一个入口接好 Fly 账户：start 时用 `SeaOrmPlugin` 已发布的连接与 `fly.accounts.totp_key`
//! 构造 `SeaOrmAccountService`，再交给 `panels` 回调注册 Panel 与业务 Resource。应用不再手写建池闭包。

use super::config::TOTP_KEY_RULE;
use super::{FlyAccountConfig, FlyAccountPlugin, FlyAccounts, FlyDatabaseAccountPlugin};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::ExposeSecret;
use kxed_livecell_fly::seaorm::account::TotpKey;
use kxed_livecell_fly::seaorm::SeaOrmAccountService;
use kxed_plugin_seaorm::sea_orm::DatabaseConnection;
use std::sync::Arc;

type BoxError = Box<dyn std::error::Error + Send + Sync>;
pub(super) type Panels = Box<dyn FnOnce(FlyPanels) -> Result<(), BoxError> + Send>;

/// `panels` 回调拿到的已就绪依赖：账户句柄交给 `Panel::new` 的 access 参数，连接交给业务 Resource 的 store。
pub struct FlyPanels {
    accounts: Arc<FlyAccounts>,
    connection: DatabaseConnection,
}

impl FlyPanels {
    /// 账户句柄，`Panel::new` 的 access 参数与业务 service 判定成员角色都用它。
    pub fn accounts(&self) -> Arc<FlyAccounts> {
        self.accounts.clone()
    }

    /// `SeaOrmPlugin` 发布的连接池，账户表与业务表在同一个库里。
    pub fn connection(&self) -> DatabaseConnection {
        self.connection.clone()
    }
}

impl FlyAccountPlugin {
    /// 用 SeaORM 账户表接好登录、二次验证、租户切换、数据库 session 与成员角色授权；依赖 `SeaOrmPlugin`，
    /// 账户表的迁移由应用排进 `SeaOrmPlugin::new().migrate::<Migrator>(lock)`。`base` 与 `home` 同 [`FlyAccounts::new`]。
    #[cfg_attr(docsrs, doc(cfg(feature = "fly-database")))]
    pub fn seaorm(base: &str, home: &str) -> Result<FlyDatabaseAccountPlugin, String> {
        let accounts = Arc::new(FlyAccounts::deferred(base, home)?);
        Ok(FlyDatabaseAccountPlugin::new(Self::new(accounts), true))
    }
}

/// 预检与 start 同一个判定：缺 `totp_key` 时两处给出同一条报错。
pub(super) fn totp_key(config: &FlyAccountConfig) -> PluginResult<TotpKey> {
    let missing = || {
        PluginError::config(format!(
            "FlyAccountPlugin::seaorm requires fly.accounts.totp_key ({TOTP_KEY_RULE}; KXED__FLY__ACCOUNTS__TOTP_KEY)"
        ))
    };
    let key = config.totp_key.as_ref().ok_or_else(missing)?;
    TotpKey::from_hex(key.expose_secret()).map_err(|_| PluginError::config(TOTP_KEY_RULE))
}

/// 连接只在 `SeaOrmPlugin` start 之后存在，所以 service 在这里才构造并填进账户句柄。
pub(super) fn install_service(accounts: &FlyAccounts, context: &PluginRun) -> PluginResult {
    let config = context.config::<FlyAccountConfig>()?;
    let key = totp_key(&config)?;
    let connection = context.require_state::<DatabaseConnection>()?;
    let service = SeaOrmAccountService::new((*connection).clone(), key, config.totp_issuer.clone())
        .map_err(|error| PluginError::config(format!("Fly account service: {error}")))?;
    accounts
        .provide_service(service)
        .map_err(PluginError::config)
}

/// 回调失败让 start 失败，已启动的 Session、Auth 与账户路由按回滚收尾。
pub(super) fn register_panels(
    panels: Panels,
    accounts: &Arc<FlyAccounts>,
    context: &PluginRun,
) -> PluginResult {
    let connection = context.require_state::<DatabaseConnection>()?;
    let ready = FlyPanels {
        accounts: accounts.clone(),
        connection: (*connection).clone(),
    };
    panels(ready).map_err(|error| PluginError::message(format!("Fly panels: {error}")))
}
