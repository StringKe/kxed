use crate::fanout::EventFanout;
use crate::metrics::EventMetrics;
use crate::registry::validate_events;
use crate::{EventOn, EventService, OnDelivery};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDeclaration, PluginError, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::AppCtx;
use kxed_fabric::FabricHandle;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::watch;

/// 在途 handler 只拿总窗口的一小段收尾，其后 Presence 的最终快照与各 plugin 的 shutdown 共用剩余期限。
const HANDLER_DRAIN_FRACTION: f32 = 0.1;
const HANDLER_DRAIN_FLOOR: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Default)]
pub struct EventCapability;

impl PluginCapability for EventCapability {}

pub struct EventPlugin {
    service: Option<Arc<EventService>>,
    abandon: watch::Sender<Option<Instant>>,
}

impl EventPlugin {
    pub fn new() -> Self {
        Self {
            service: None,
            abandon: watch::Sender::new(None),
        }
    }

    /// 校验二进制里全部 `#[event]` 与 `#[on]` 声明：name 唯一、长度合法、订阅的 Event 已声明。
    pub fn validate() -> PluginResult {
        validate_events()
    }

    fn service(&self) -> PluginResult<&Arc<EventService>> {
        self.service
            .as_ref()
            .ok_or_else(|| PluginError::message("EventService has not started"))
    }

    fn close(&mut self) {
        if let Some(service) = self.service.take() {
            service.deactivate();
            service.clear();
        }
    }
}

impl Default for EventPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl Plugin for EventPlugin {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.provide_capability::<EventCapability>();
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        validate_events()
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let fabric = ctx.require_state::<FabricHandle>()?;
        let handlers = || inventory::iter::<EventOn>.into_iter();
        let with_durable = handlers()
            .filter(|handler| handler.delivery == OnDelivery::Durable)
            .map(|handler| handler.event);
        let metrics = Arc::new(
            EventMetrics::with_names(handlers().map(|handler| handler.event))
                .with_durable(with_durable),
        );
        let (fanout, runners) = EventFanout::from_handlers(
            inventory::iter::<EventOn>,
            metrics,
            AppCtx::new(ctx.app_state()),
        );
        let command_process = kxed_core::command::CommandProcess::is_active(&ctx.app_state());
        let service = EventService::new(fabric.as_ref().clone(), fanout, Some(ctx.health()))
            .for_command_process(command_process);
        // 先钉住全图 activation 再 provide：服务对任何持有者可见的第一刻起就带着完整准入闸门，
        // 不依赖 `open` 尚为 false 这一时序巧合来兜底。
        service.bind_activation(ctx.activation());
        let service = ctx.provide(service)?;
        self.service = Some(service.clone());
        for (index, runner) in runners.into_iter().enumerate() {
            ctx.spawn(
                format!("subscriber:{index}"),
                runner.run(self.abandon.subscribe()),
            )?;
        }
        Ok(())
    }

    async fn ready(&mut self, _ctx: PluginRun) -> PluginResult {
        self.service()?.activate();
        Ok(())
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        // 前面的 plugin 已用掉大半窗口时，slice 会退化成全部剩余；最多取一半，Presence 的最终快照仍有时间发出。
        let grace = ctx
            .slice(HANDLER_DRAIN_FRACTION, HANDLER_DRAIN_FLOOR)
            .min(ctx.remaining() / 2);
        self.abandon.send_replace(Some(Instant::now() + grace));
        if let Some(service) = &self.service {
            service.deactivate();
            service.clear();
        }
        Ok(())
    }

    async fn shutdown(&mut self, _ctx: PluginStop) -> PluginResult {
        self.close();
        Ok(())
    }
}

impl Drop for EventPlugin {
    fn drop(&mut self) {
        self.close();
    }
}
