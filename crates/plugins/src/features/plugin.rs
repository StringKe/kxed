use crate::features::handle::{check_name, DeclaredFeature};
use crate::features::store::{FeatureStore, FeaturesTables, FeaturesWriteLock};
use crate::features::{
    FeatureMeta, FeatureRollout, FeatureSnapshot, Features, FeaturesConfig, FeaturesError,
};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::seaorm::sea_orm_migration::MigrationTrait;
use crate::seaorm::SeaOrmPlugin;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStopToken,
    ProcessLocalProbe,
};
use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

/// 在 SeaORM 连接之上提供 [`Features`]。开关与缺省放量在代码里声明，覆盖表由应用的 Migrator 建立
/// （[`FeaturesPlugin::migrations`]），服务进程按 `features.refresh_interval` 重读覆盖表。
#[derive(Default)]
pub struct FeaturesPlugin {
    features: Vec<(String, FeatureRollout, FeatureMeta)>,
    audit_log: bool,
    global_snapshot: FeatureSnapshot,
}

impl FeaturesPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 返回可在插件装配阶段传给同步钩子的全局开关快照句柄；启动、写操作与定时刷新时自动更新同一份底层快照。
    pub fn snapshot(&self) -> FeatureSnapshot {
        self.global_snapshot.clone()
    }

    /// `enable`、`disable` 与删到行的 `reset` 在同一事务里写一条 `audit::record`（entity `kxed_features`），记开关名与 scope；表由应用 Migrator 里的 `audit::history_migrations()` 建，服务进程启动时读不到这张表就启动失败。
    #[must_use]
    pub fn with_audit_log(mut self) -> Self {
        self.audit_log = true;
        self
    }

    /// 声明一个开关与它没有覆盖时的放量。名字只用 `[a-z0-9_.-]`，1 到 `MAX_FEATURE_NAME_BYTES` 字节，不能重复；不合规的声明由预检与启动以同一条配置错误拒绝。
    #[must_use]
    pub fn with_feature(self, name: impl Into<String>, rollout: FeatureRollout) -> Self {
        self.with_feature_meta(name, rollout, FeatureMeta::default())
    }

    /// 声明一个开关、缺省放量以及管理页展示用的业务名称与用途说明。
    #[must_use]
    pub fn with_feature_meta(
        mut self,
        name: impl Into<String>,
        rollout: FeatureRollout,
        meta: FeatureMeta,
    ) -> Self {
        let name = name.into();
        self.global_snapshot
            .seed(&name, rollout.admits(&name, None));
        self.features.push((name, rollout, meta));
        self
    }

    /// 覆盖表与跨进程写入锁的迁移。应用把它们并进自己的 `Migrator::migrations()`，与业务表在同一把迁移锁下执行；`down` 删除对应表。
    pub fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(FeaturesTables), Box::new(FeaturesWriteLock)]
    }
}

impl Plugin for FeaturesPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<SeaOrmPlugin>();
        #[cfg(feature = "seaorm-migration")]
        {
            dependencies.publish(crate::seaorm::PluginMigrations::new(
                "features",
                crate::seaorm::PRIORITY_PLUGIN,
                Self::migrations,
            ));
            if self.audit_log {
                dependencies.publish(crate::seaorm::PluginMigrations::audit("features"));
            }
        }
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<FeaturesConfig>()?;
        Ok(())
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        let mut seen = std::collections::HashSet::new();
        for (name, rollout, _) in &self.features {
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
        let declared: HashMap<Arc<str>, DeclaredFeature> = self
            .features
            .iter()
            .map(|(name, rollout, meta)| {
                (
                    Arc::from(name.as_str()),
                    DeclaredFeature {
                        rollout: *rollout,
                        meta: meta.clone(),
                    },
                )
            })
            .collect();
        let store = FeatureStore::new(db.clone(), self.audit_log);
        let features = ctx.provide(Features::new(declared, store, self.global_snapshot.clone()))?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表与首次读表只在服务进程进行。
        if CommandProcess::is_active(&ctx.app_state()) {
            return Ok(());
        }
        features.refresh().await.map_err(missing_table)?;
        if self.audit_log {
            let probe = db.execute_unprepared("SELECT 1 FROM kxed_audit_log WHERE 1 = 0");
            probe.await.map_err(|_| PluginError::config("FeaturesPlugin::with_audit_log needs the kxed_audit_log table: put audit::history_migrations() first in the application Migrator"))?;
        }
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
    crate::seaorm::sql::run_reload_loop(
        reload,
        interval,
        stop,
        || tracing::info!("feature overrides are readable again"),
        |error| {
            tracing::warn!(%error, "feature overrides could not be reloaded; keeping the last snapshot");
        },
    )
    .await
}

fn missing_table(error: FeaturesError) -> PluginError {
    match error {
        FeaturesError::Unavailable | FeaturesError::OverridesExhausted => {
            PluginError::message(error.to_string())
        }
        _ => PluginError::message(
            "the feature override table is missing or outdated: put FeaturesPlugin::migrations() into the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::refresh;
    use kxed_core::plugin::PluginStopSignal;
    use kxed_core::testing::{pin_callsite_interest, EVENT_LIMIT};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::sync::Notify;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    /// 只留 message：重读失败与恢复各写一条，断言的正是它们出现的次数。
    #[derive(Default)]
    struct Messages(Mutex<Vec<String>>);

    impl Messages {
        fn drain(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    struct Collect(Vec<String>);

    impl Visit for Collect {
        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "message" {
                self.0
                    .push(format!("{value:?}").trim_matches('"').to_owned());
            }
        }
    }

    /// 断言只关心条数与出现顺序，按事件的 message 收进共享缓冲。
    struct Recording(Arc<Messages>);

    impl Subscriber for Recording {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &Record<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            let mut collect = Collect(Vec::new());
            event.record(&mut collect);
            self.0 .0.lock().unwrap().extend(collect.0);
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    /// 重读失败只在首次失败与恢复时各写一条日志，中间连续失败保持静默。
    #[tokio::test]
    async fn a_failing_reload_logs_once_and_the_recovery_logs_once() {
        pin_callsite_interest();
        let outcome = Arc::new(AtomicUsize::new(0));
        let reloading = outcome.clone();
        let reload = move || {
            let failing = reloading.fetch_add(1, Ordering::SeqCst) < 3;
            async move {
                if failing {
                    Err(crate::features::FeaturesError::Unavailable)
                } else {
                    Ok(())
                }
            }
        };
        let (signal, stop) = PluginStopSignal::new();
        let messages = Arc::new(Messages::default());
        let observed = messages.clone();
        let guard = tracing::subscriber::set_default(Recording(observed));
        let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
        tokio::time::timeout(EVENT_LIMIT, async {
            while outcome.load(Ordering::SeqCst) < 4 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        })
        .await
        .expect("three failures and one recovery run");
        signal.cancel();
        tokio::time::timeout(EVENT_LIMIT, looping)
            .await
            .expect("the loop ends with the stop")
            .expect("the loop returns without panicking")
            .expect("the stop ends the loop normally");
        drop(guard);
        let seen = messages.drain();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert!(seen[0].contains("could not be reloaded"), "{seen:?}");
        assert!(seen[1].contains("readable again"), "{seen:?}");
    }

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
