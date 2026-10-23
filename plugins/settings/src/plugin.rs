use crate::handle::Groups;
use crate::store::{SettingsRows, SettingsTables};
use crate::{SettingsConfig, SettingsError};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStopToken,
    ProcessLocalProbe,
};
use kxed_plugin_seaorm::sea_orm::DatabaseConnection;
use kxed_plugin_seaorm::sea_orm_migration::MigrationTrait;
use kxed_plugin_seaorm::SeaOrmPlugin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 在 SeaORM 连接之上提供运行期设置。设置组在代码里声明（`#[derive(SettingsGroup)]`），设置表由应用的 Migrator 建立
/// （[`SettingsPlugin::migrations`]），服务进程按 `settings.refresh_interval` 重读设置表。
#[derive(Default)]
pub struct SettingsPlugin;

impl SettingsPlugin {
    pub fn new() -> Self {
        Self
    }

    /// 设置表 `kxed_settings` 的迁移。应用把它并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行；
    /// `down` 删除这张表连同全部已保存的设置。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(SettingsTables)]
    }
}

impl Plugin for SettingsPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SeaOrmPlugin>();
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论；两个类型共用一个组名同样是配置错误。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<SettingsConfig>()?;
        match crate::registry::shared_name() {
            Some(message) => Err(PluginError::config(message)),
            None => Ok(()),
        }
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SettingsConfig>()?;
        let db = ctx.require_state::<DatabaseConnection>()?;
        let groups = ctx.provide(Groups::new(SettingsRows::new(db)))?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表与首次读表只在服务进程进行。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        groups.refresh().await.map_err(missing_table)?;
        let refreshing = refresh(groups, config.refresh_interval, ctx.stop_token());
        ctx.spawn("settings-refresh", refreshing)
    }
}

/// 读不到表时保留上一份快照，故障与恢复各写一条日志，不随间隔逐次刷屏。
async fn refresh(groups: Arc<Groups>, interval: Duration, stop: PluginStopToken) -> PluginResult {
    let failing = AtomicBool::new(false);
    loop {
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(interval) => {}
        }
        match groups.refresh().await {
            Ok(()) if failing.swap(false, Ordering::Relaxed) => {
                tracing::info!("settings are readable again");
            }
            Ok(()) => {}
            Err(error) if !failing.swap(true, Ordering::Relaxed) => {
                tracing::warn!(%error, "settings could not be reloaded; keeping the last snapshot");
            }
            Err(_) => {}
        }
    }
}

fn missing_table(error: SettingsError) -> PluginError {
    match error {
        SettingsError::Unavailable => PluginError::message(error.to_string()),
        _ => PluginError::message(
            "the settings table is missing or outdated: put SettingsPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}
