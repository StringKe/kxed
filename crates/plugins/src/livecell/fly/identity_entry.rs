//! `FlyAccountPlugin::with_identity` 与 `FlyAccountPlugin::with_identity_realm` 入口：
//! 支持将 Fly 管理后台直接挂在统一四表身份底座（[`IdentityHandle`]）的任意指定 Realm 上，实现单应用多 Realm 共用唯一四表内核。

use super::identity_service::FlyIdentityService;
use super::{FlyAccountPlugin, FlyAccounts};
use crate::identity::{IdentityHandle, TenancyService};
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use std::sync::Arc;

impl FlyAccountPlugin {
    /// 返回当前 `FlyAccountPlugin` 持有的 [`FlyAccounts`] 共享句柄，便于同时传给独立 `AuthPlugin`。
    pub fn accounts(&self) -> &Arc<FlyAccounts> {
        &self.accounts
    }

    /// 将 Fly 管理后台直接挂到已构造的统一身份底座句柄（[`IdentityHandle`]）的指定 `realm` 上，
    /// 支持单应用多 Realm（如员工后台 `staff`、C 端 `customer`、租户后台 `partner`）共用同一四表内核。
    pub fn with_identity(
        handle: IdentityHandle,
        realm: impl Into<String>,
        base: &str,
        home: &str,
    ) -> Result<Self, PluginError> {
        let realm = realm.into();
        let tenancy = handle
            .config()
            .enable_tenancy_tables
            .then(|| TenancyService::new(handle.clone()));
        let service = FlyIdentityService::new(handle, realm, tenancy);
        let accounts = Arc::new(FlyAccounts::new(base, home, service)?);
        Ok(Self::new(accounts))
    }

    /// 将 Fly 管理后台绑定到同一 `App` 上由 [`crate::identity::IdentityPlugin`] 发布的统一身份底座的指定 `realm`。
    /// 启动期自动依赖 `IdentityCapability` 并从 `AppState` 获取 `IdentityHandle` 与可选 `TenancyService`。
    pub fn with_identity_realm(
        realm: impl Into<String>,
        base: &str,
        home: &str,
    ) -> Result<Self, PluginError> {
        let accounts = Arc::new(FlyAccounts::deferred(base, home)?);
        let mut plugin = Self::new(accounts);
        plugin.identity_realm = Some(realm.into());
        Ok(plugin)
    }
}

/// 延迟绑定模式（`with_identity_realm`）在 `start()` 阶段从 `AppState` 读取 `IdentityHandle` 与可选 `TenancyService`，
/// 构造 [`FlyIdentityService`] 并按需接通 Cedar `EntityStore` 成员同步。
pub(super) async fn install_deferred_identity_realm(
    accounts: &FlyAccounts,
    context: &PluginRun,
    realm: &str,
) -> PluginResult {
    let handle = context
        .app_state()
        .get::<IdentityHandle>()
        .ok_or_else(|| {
            PluginError::config(
                "FlyAccountPlugin::with_identity_realm requires IdentityPlugin to provide IdentityHandle",
            )
        })?;
    let tenancy = context
        .app_state()
        .get::<TenancyService>()
        .map(|svc| (*svc).clone())
        .or_else(|| {
            handle
                .config()
                .enable_tenancy_tables
                .then(|| TenancyService::new((*handle).clone()))
        });
    let config = context.config::<super::FlyAccountConfig>()?;
    #[allow(unused_mut)]
    let mut service = FlyIdentityService::new((*handle).clone(), realm, tenancy)
        .with_force_password_change_on_reset(config.force_password_change_on_reset);
    #[cfg(feature = "livecell-fly-seaorm")]
    {
        service = super::seaorm::attach_cedar_membership_hook(accounts, context, service).await?;
    }
    accounts
        .provide_service(service)
        .map_err(PluginError::config)
}
