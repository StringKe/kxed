use crate::handle::check_name;
use crate::store::{FeatureStore, FeaturesTables};
use crate::{FeatureRollout, Features, FeaturesConfig, FeaturesError};
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStopToken,
    ProcessLocalProbe,
};
use kxed_plugin_seaorm::sea_orm::DatabaseConnection;
use kxed_plugin_seaorm::sea_orm_migration::MigrationTrait;
use kxed_plugin_seaorm::SeaOrmPlugin;
use std::collections::HashMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 在 SeaORM 连接之上提供 [`Features`]。开关与缺省放量在代码里声明，覆盖表由应用的 Migrator 建立
/// （[`FeaturesPlugin::migrations`]），服务进程按 `features.refresh_interval` 重读覆盖表。
#[derive(Default)]
pub struct FeaturesPlugin {
    features: Vec<(String, FeatureRollout)>,
}

impl FeaturesPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 声明一个开关与它没有覆盖时的放量。名字只用 `[a-z0-9_.-]`，1 到 `MAX_FEATURE_NAME_BYTES` 字节，
    /// 不能重复；不合规的声明由预检与启动以同一条配置错误拒绝。
    #[must_use]
    pub fn with_feature(mut self, name: impl Into<String>, rollout: FeatureRollout) -> Self {
        self.features.push((name.into(), rollout));
        self
    }

    /// 覆盖表 `kxed_features` 的迁移。应用把它并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行；
    /// `down` 删除这张表连同全部覆盖。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(FeaturesTables)]
    }
}

impl Plugin for FeaturesPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SeaOrmPlugin>();
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<FeaturesConfig>()?;
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        let mut seen = std::collections::HashSet::new();
        for (name, rollout) in &self.features {
            check_name(name).map_err(PluginError::config)?;
            if !seen.insert(name.as_str()) {
                return Err(PluginError::config(format!(
                    "features: `{name}` is declared twice"
                )));
            }
            if rollout.percent_value().is_some_and(|percent| percent > 100) {
                return Err(PluginError::config(format!(
                    "features: `{name}` rolls out to more than 100 percent"
                )));
            }
        }
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<FeaturesConfig>()?;
        let db = ctx.require_state::<DatabaseConnection>()?;
        let declared: HashMap<Arc<str>, FeatureRollout> = self
            .features
            .iter()
            .map(|(name, rollout)| (Arc::from(name.as_str()), *rollout))
            .collect();
        let features = ctx.provide(Features::new(declared, FeatureStore::new(db)))?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表与首次读表只在服务进程进行。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        features.refresh().await.map_err(missing_table)?;
        let reload = move || {
            let features = features.clone();
            async move { features.refresh().await }
        };
        let refreshing = refresh(reload, config.refresh_interval, ctx.stop_token());
        ctx.spawn("features-refresh", refreshing)
    }
}

/// 读不到表时保留上一份快照继续判定，故障与恢复各写一条日志，不随间隔逐次刷屏。
/// 进行中的重读也随 stop 放弃：黑洞里的连接让查询一直挂着，等它会耗尽停机预算，关池也等不到连接归还。
async fn refresh<F, Fut>(reload: F, interval: Duration, stop: PluginStopToken) -> PluginResult
where
    F: Fn() -> Fut,
    Fut: Future<Output = Result<(), FeaturesError>>,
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
                tracing::info!("feature overrides are readable again");
            }
            Ok(()) => {}
            Err(error) if !failing.swap(true, Ordering::Relaxed) => {
                tracing::warn!(%error, "feature overrides could not be reloaded; keeping the last snapshot");
            }
            Err(_) => {}
        }
    }
}

fn missing_table(error: FeaturesError) -> PluginError {
    match error {
        FeaturesError::Unavailable => PluginError::message(error.to_string()),
        _ => PluginError::message(
            "the feature override table is missing or outdated: put FeaturesPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::refresh;
    use kxed_core::plugin::PluginStopSignal;
    use kxed_core::testing::EVENT_LIMIT;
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
}
