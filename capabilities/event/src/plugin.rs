use crate::fanout::EventFanout;
use crate::metrics::EventMetrics;
use crate::registry::validate_events;
use crate::service::{clear_active, install_active};
use crate::{EventOn, EventService, Events};
use kxed_core::plugin::{
    Plugin, PluginBuild, PluginCapability, PluginDependencies, PluginDrain, PluginError,
    PluginFuture, PluginReady, PluginResult, PluginShutdown, PluginStart,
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
    declarations: Events,
    service: Option<Arc<EventService>>,
    abandon: watch::Sender<Option<Instant>>,
}

impl EventPlugin {
    pub fn new(declarations: Events) -> Self {
        Self {
            declarations,
            service: None,
            abandon: watch::Sender::new(None),
        }
    }

    pub fn validate(declarations: &Events) -> PluginResult {
        validate_events(declarations)
    }

    fn service(&self) -> PluginResult<&Arc<EventService>> {
        self.service
            .as_ref()
            .ok_or_else(|| PluginError::message("EventService has not started"))
    }

    fn close(&mut self) {
        if let Some(service) = self.service.take() {
            service.deactivate();
            clear_active(&service);
            service.clear();
        }
    }
}

impl Default for EventPlugin {
    fn default() -> Self {
        Self::new(Events::default())
    }
}

impl Plugin for EventPlugin {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.provide_capability::<EventCapability>();
    }

    fn build(&mut self, _ctx: &mut PluginBuild) -> PluginResult {
        validate_events(&self.declarations)
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let fabric = ctx.require_state::<FabricHandle>()?;
            let metrics = Arc::new(EventMetrics::with_identities(
                inventory::iter::<EventOn>
                    .into_iter()
                    .map(|handler| handler.identity),
            ));
            let (fanout, runners) = EventFanout::from_handlers(
                inventory::iter::<EventOn>,
                metrics,
                AppCtx::new(ctx.app_state()),
            );
            let service = EventService::new(fabric.as_ref().clone(), fanout, Some(ctx.health()));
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
            install_active(&service)
        })
    }

    fn ready<'a>(&'a mut self, _ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            self.service()?.activate();
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            // 前面的 plugin 已用掉大半窗口时，slice 会退化成全部剩余；最多取一半，Presence 的最终快照仍有时间发出。
            let grace = ctx
                .slice(HANDLER_DRAIN_FRACTION, HANDLER_DRAIN_FLOOR)
                .min(ctx.remaining() / 2);
            self.abandon.send_replace(Some(Instant::now() + grace));
            if let Some(service) = &self.service {
                service.deactivate();
                clear_active(service);
                service.clear();
            }
            Ok(())
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: PluginShutdown) -> PluginFuture<'a> {
        Box::pin(async move {
            self.close();
            Ok(())
        })
    }
}

impl Drop for EventPlugin {
    fn drop(&mut self) {
        self.close();
    }
}
