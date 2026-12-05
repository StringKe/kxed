use crate::notify::channel::ChannelRegistry;
use crate::notify::relay::NotifyRelay;
use crate::notify::store::NotifyStore;
use crate::notify::{NotifyChannel, NotifyConfig, NotifyError};
use crate::seaorm::sea_orm::DatabaseConnection;
use crate::seaorm::SeaOrmPlugin;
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

/// 在 SeaORM 连接之上提供 [`NotifyStore`] 并托管 outbox relay。三张表由应用的 Migrator 建立（[`NotifyStore::migrations`]）；在线推送经 host 注入的 `InstalledUserPush`，facade 已经装好。
#[derive(Default)]
pub struct NotifyPlugin {
    relay: Option<Arc<NotifyRelay>>,
    channels: ChannelRegistry,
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
}

impl Plugin for NotifyPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies
            .require::<SeaOrmPlugin>()
            .provide_capability::<NotifyCapability>();
        #[cfg(feature = "seaorm-migration")]
        dependencies.publish(crate::seaorm::PluginMigrations::new(
            "notify",
            crate::seaorm::PRIORITY_PLUGIN,
            NotifyStore::migrations,
        ));
        self.channels.declare(dependencies);
    }

    fn check_config(&self, probe: &ProcessLocalProbe) -> PluginResult {
        Self::check_type_config(probe)?;
        self.channels.check().map_err(PluginError::message)
    }

    /// 预检对没有任何取值的 section 不做校验，这里读一次才与 start 同结论。
    fn check_type_config(probe: &ProcessLocalProbe) -> PluginResult {
        probe.config::<NotifyConfig>()?;
        Ok(())
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let config = ctx.config::<NotifyConfig>()?;
        let db = ctx.require_state::<DatabaseConnection>()?;
        let push = ctx.app_state().get::<InstalledUserPush>().ok_or_else(|| {
            PluginError::message(
                "NotifyPlugin needs kxed_core::push_spi::InstalledUserPush in the framework state: the kxed facade installs it with the `notify` feature, a custom host must provide its own before registering plugins",
            )
        })?;
        let channels = Arc::new(self.channels.clone());
        let store = NotifyStore::new(db)
            .with_channels(channels)
            .with_inbox_refresh((*push).clone(), ctx.app_state());
        let store = ctx.provide(store)?;
        // 命令进程不自动迁移，`migrate up` 自己就要先启动全部 plugin：缺表只在服务进程判定。
        let command = CommandProcess::is_active(&ctx.app_state());
        if !command {
            store.check_tables().await.map_err(missing_tables)?;
        }
        let relay = ctx.provide(NotifyRelay::new(store, push, config))?;
        // 命令进程没有连接，推送在那里只会被拒绝：outbox 留给服务进程消费。
        if !command {
            let running = relay.clone().run(ctx.app_state(), ctx.stop_token());
            ctx.spawn("notify-relay", running)?;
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
