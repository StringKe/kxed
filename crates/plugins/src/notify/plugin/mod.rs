use crate::notify::channel::ChannelRegistry;
use crate::notify::relay::NotifyRelay;
use crate::notify::store::{NotifyStore, NotifyStoreBackend, NotifyTables, SqlNotifyStore};
use crate::notify::{NotifyChannel, NotifyConfig, NotifyError, NotifyEventHook, NotifyEventSink};
use crate::seaorm::SeaOrmPlugin;
use crate::seaorm::sea_orm::DatabaseConnection;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{
    Plugin, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun, PluginStop,
    ProcessLocalProbe,
};
use kxed_core::push_spi::InstalledUserPush;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// relay 收尾进行中的一轮只取退出窗口的一段，并为交还租约留出余量，剩余期限留给其后的 plugin。
const ROUND_FRACTION: f32 = 0.25;
const ROUND_FLOOR: Duration = Duration::from_millis(500);
const SURRENDER_FRACTION: f32 = 0.1;
const SURRENDER_FLOOR: Duration = Duration::from_millis(250);

/// 在 start 或 drain 里发通知的 plugin 用 `require_capability::<NotifyCapability>()` 排在本 plugin 之后。
pub struct NotifyCapability;

impl PluginCapability for NotifyCapability {
    const HINT: Option<kxed_core::plugin::CapabilityHint> = Some(
        kxed_core::plugin::CapabilityHint::new("NotifyPlugin::new()", "notify"),
    );
}

/// 在 SeaORM 连接或自定义 [`NotifyStoreBackend`] 之上提供 [`NotifyStore`] 并托管 outbox relay。
/// 默认 SQL 后端的三张表由应用的 Migrator 建立（[`NotifyStore::migrations`] / [`NotifyStore::migrations_for`]）；在线推送经 host 注入的 `InstalledUserPush`，facade 已经装好。
#[derive(Default)]
pub struct NotifyPlugin {
    relay: Option<Arc<NotifyRelay>>,
    channels: ChannelRegistry,
    custom_store: Option<Arc<dyn NotifyStoreBackend>>,
    event_sink: Option<Arc<dyn NotifyEventSink>>,
    tables: Option<Result<NotifyTables, NotifyError>>,
}

impl NotifyPlugin {
    pub fn new() -> Self {
        Self::default()
    }

    /// 登记一个应用通道，通知的 `via` 用 `Channels::custom(name)` 选它。名字是 1 到 32 字节的 `[a-z0-9_.-]`，不能是 `push`、`database` 或已登记的名字；违反时 `config check` 与启动都以配置错误失败。
    #[must_use]
    pub fn with_channel(mut self, name: impl Into<String>, channel: impl NotifyChannel) -> Self {
        self.channels.register(name.into(), channel);
        self
    }

    /// 注入自定义 [`NotifyStoreBackend`]；启用后不强依赖 `SeaOrmPlugin`，也不会向迁移计划发布默认 SQL 迁移。
    #[must_use]
    pub fn with_store(mut self, store: Arc<dyn NotifyStoreBackend>) -> Self {
        self.custom_store = Some(store);
        self
    }

    /// 注入标准脱敏通知事件接收器（用于接入统一事件总线或外部审计管线）。
    #[must_use]
    pub fn with_event_sink(mut self, sink: Arc<dyn NotifyEventSink>) -> Self {
        self.event_sink = Some(sink);
        self
    }

    /// 为默认 SQL 后端设置统一表前缀（如 `"app_"` -> `app_notifications`、`app_notify_outbox`、`app_notify_dead_letter`）。
    #[must_use]
    pub fn with_table_prefix(mut self, prefix: impl AsRef<str>) -> Self {
        self.tables = Some(NotifyTables::with_prefix(prefix.as_ref()));
        self
    }

    /// 为默认 SQL 后端显式指定三张表名。
    #[must_use]
    pub fn with_tables(mut self, tables: NotifyTables) -> Self {
        self.tables = Some(tables.validate().map(|()| tables));
        self
    }

    fn resolve_tables(&self) -> PluginResult<NotifyTables> {
        match &self.tables {
            Some(Ok(tables)) => Ok(tables.clone()),
            Some(Err(error)) => Err(PluginError::message(error.to_string())),
            None => Ok(NotifyTables::default()),
        }
    }
}

impl Plugin for NotifyPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<NotifyCapability>();
        if self.custom_store.is_none() {
            dependencies.require::<SeaOrmPlugin>();
            #[cfg(feature = "seaorm-migration")]
            {
                let tables = self
                    .tables
                    .as_ref()
                    .and_then(|res| res.as_ref().ok().cloned())
                    .unwrap_or_default();
                dependencies.publish(crate::seaorm::PluginMigrations::new(
                    "notify",
                    crate::seaorm::PRIORITY_PLUGIN,
                    move || SqlNotifyStore::migrations_unchecked(tables.clone()),
                ));
            }
        }
        self.channels.declare(dependencies);
        #[cfg(feature = "redis")]
        dependencies.after::<crate::redis::RedisPlugin>();
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        if self.custom_store.is_none() {
            self.resolve_tables()?;
        }
        self.channels.check().map_err(PluginError::message)
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<NotifyConfig>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        ctx.register_trace_contributor(Arc::new(crate::outbox::trace::OutboxTraceContributor))?;
        if let Some(sink) = self.event_sink.clone() {
            ctx.provide(NotifyEventHook::new(sink))?;
        }
        let config = ctx.config::<NotifyConfig>()?;
        let push = ctx.app_state().get::<InstalledUserPush>().ok_or_else(|| {
            PluginError::message(
                "NotifyPlugin needs kxed_core::push_spi::InstalledUserPush in the framework state: the kxed facade installs it with the `notify` feature, a custom host must provide its own before registering plugins",
            )
        })?;
        let channels = Arc::new(self.channels.clone());
        let backend: Arc<dyn NotifyStoreBackend> = match self.custom_store.clone() {
            Some(store) => store,
            None => {
                let tables = self.resolve_tables()?;
                let db = ctx.require_state::<DatabaseConnection>()?;
                Arc::new(
                    SqlNotifyStore::with_tables(db, tables)
                        .map_err(|error| PluginError::message(error.to_string()))?,
                )
            }
        };
        let wakeup = crate::outbox::OutboxWakeup::from_plugin_run(&ctx, "notify");
        let store = NotifyStore::from_backend(backend)
            .with_channels(channels)
            .with_inbox_refresh((*push).clone(), ctx.app_state())
            .with_wakeup(wakeup);
        let store = ctx.provide(store)?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表只在服务进程判定。
        let command = CommandProcess::is_active(&ctx.app_state());
        if !command {
            store.check_tables().await.map_err(missing_tables)?;
        }
        let relay = ctx.provide(NotifyRelay::new(store, push, config))?;
        // 命令进程没有连接，推送在那里只会被拒绝：outbox 留给服务进程消费。
        if !command {
            let running =
                relay
                    .clone()
                    .run(ctx.app_state(), ctx.stop_token(), ctx.background_drain());
            ctx.spawn_worker("notify-relay", running)?;
            self.relay = Some(relay);
        }
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        if let Some(relay) = self.relay.take() {
            let reserve = ctx.slice(SURRENDER_FRACTION, SURRENDER_FLOOR);
            let round = ctx.slice(ROUND_FRACTION, ROUND_FLOOR);
            let remaining = ctx.remaining();
            let grace = round.min(remaining.saturating_sub(reserve));
            let now = Instant::now();
            relay.stop_by(now + grace, now + (grace + reserve).min(remaining));
        }
        Ok(())
    }
}

fn missing_tables(error: NotifyError) -> PluginError {
    match error {
        NotifyError::Unavailable => PluginError::message(error.to_string()),
        _ => PluginError::message(
            "notify tables are missing or outdated: put NotifyStore::migrations() at the front of the Migrator registered with SeaOrmPlugin::new().migrate::<Migrator>(lock), or run `migrate up`",
        ),
    }
}

#[cfg(all(test, feature = "seaorm-sqlite", feature = "testing"))]
mod tests;
