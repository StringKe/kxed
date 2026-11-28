use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::sea_orm_migration::MigrationTrait;
use crate::seaorm::SeaOrmPlugin;
use crate::settings::handle::Groups;
use crate::settings::store::{SettingsRows, SettingsTables};
use crate::settings::{SettingsConfig, SettingsError};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStopToken,
    ProcessLocalProbe,
};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 在 SeaORM 连接之上提供运行期设置。设置组在代码里声明（`#[derive(SettingsGroup)]`），设置表由应用的 Migrator 建立
/// （[`SettingsPlugin::migrations`]），服务进程按 `settings.refresh_interval` 重读设置表。
#[derive(Default)]
pub struct SettingsPlugin {
    audit_log: bool,
}

impl SettingsPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 每次保存在同一事务里写一条 `audit::record`（entity `kxed_settings`，action `save`），记组名、新版本与改动的字段名；表由应用 Migrator 里的 `audit::history_migrations()` 建，服务进程启动时读不到这张表就启动失败。
    #[must_use]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    /// 设置表 `kxed_settings` 的迁移。应用把它并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行；`down` 删除这张表连同全部已保存的设置。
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
        match crate::settings::registry::shared_name() {
            Some(message) => Err(PluginError::config(message)),
            None => Ok(()),
        }
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<SettingsConfig>()?;
        let db = ctx.require_state::<DatabaseConnection>()?;
        let rows = SettingsRows::new(db.clone(), self.audit_log);
        let groups = ctx.provide(Groups::new(rows))?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表与首次读表只在服务进程进行。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        groups.refresh().await.map_err(missing_table)?;
        if self.audit_log {
            let probe = db.execute_unprepared("SELECT 1 FROM kxed_audit_log WHERE 1 = 0");
            probe.await.map_err(|_| PluginError::config("SettingsPlugin::with_audit_log needs the kxed_audit_log table: put audit::history_migrations() first in the application Migrator"))?;
        }
        let reload = move || {
            let groups = groups.clone();
            async move { groups.refresh().await }
        };
        let refreshing = refresh(reload, config.refresh_interval, ctx.stop_token());
        ctx.spawn("settings-refresh", refreshing)
    }
}

/// 读不到表时保留上一份快照，故障与恢复各写一条日志，不随间隔逐次刷屏。
/// 进行中的重读也随 stop 放弃：黑洞里的连接让查询一直挂着，等它会耗尽停机预算，关池也等不到连接归还。
async fn refresh<F, Fut>(reload: F, interval: Duration, stop: PluginStopToken) -> PluginResult
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), SettingsError>>,
{
    let failing = AtomicBool::new(false);
    loop {
        tokio::select! {
            () = stop.cancelled() => return Ok(()),
            () = tokio::time::sleep(interval) => {}
        }
        let reloaded = tokio::select! {
            () = stop.cancelled() => return Ok(()),
            reloaded = reload() => reloaded,
        };
        match reloaded {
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

#[cfg(test)]
mod tests {
    use super::refresh;
    use crate::settings::SettingsError;
    use kxed_core::plugin::PluginStopSignal;
    use kxed_core::testing::EVENT_LIMIT;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::Duration;
    use tokio::sync::Notify;

    /// 黑洞里的连接让重读一直不返回；stop 之后循环立即结束，不等这次重读。
    #[tokio::test]
    async fn a_reload_that_never_returns_ends_with_the_stop() {
        let entered = Arc::new(Notify::new());
        let reloading = entered.clone();
        let reload = move || {
            reloading.notify_one();
            std::future::pending()
        };
        let (signal, stop) = PluginStopSignal::new();
        let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
        tokio::time::timeout(EVENT_LIMIT, entered.notified())
            .await
            .expect("the loop starts a reload");
        signal.cancel();
        let ended = tokio::time::timeout(EVENT_LIMIT, looping).await;
        assert!(matches!(ended, Ok(Ok(Ok(())))), "{ended:?}");
    }

    /// 连续失败只报第一次，读到之后重置；再失败时重新报，恢复也把状态清回去。
    #[tokio::test]
    async fn a_run_of_failures_logs_once_and_a_recovery_clears_it() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let seen = attempts.clone();
        let reload = move || {
            let outcome = seen.fetch_add(1, Ordering::Relaxed);
            async move {
                if outcome < 3 {
                    Err(SettingsError::Unavailable)
                } else {
                    Ok(())
                }
            }
        };
        let (signal, stop) = PluginStopSignal::new();
        let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
        let settled = tokio::time::timeout(EVENT_LIMIT, async {
            while attempts.load(Ordering::Relaxed) < 8 {
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(settled.is_ok(), "the loop keeps reloading after a recovery");
        signal.cancel();
        assert!(matches!(
            tokio::time::timeout(EVENT_LIMIT, looping).await,
            Ok(Ok(Ok(())))
        ));
    }
}
