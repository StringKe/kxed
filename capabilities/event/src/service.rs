use crate::codec::encode_event;
use crate::fanout::{EventFanout, EventRoute};
use crate::log_gate::RejectLog;
use crate::wire::{decode_event_frame, encode_event_frame, event_frame_len, event_payload_limit};
use crate::{Bytes, Event, EventMetricsSnapshot, Reject};
use kxed_core::plugin::{PluginActivation, PluginHealth};
use kxed_core::TraceContext;
use kxed_fabric::{FabricHandle, TopicId, KIND_EVENT};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub struct EventService {
    fabric: FabricHandle,
    fanout: EventFanout,
    health: Option<PluginHealth>,
    open: AtomicBool,
    activation: OnceLock<PluginActivation>,
    command_process: bool,
}

impl EventService {
    pub(crate) fn new(
        fabric: FabricHandle,
        fanout: EventFanout,
        health: Option<PluginHealth>,
    ) -> Self {
        Self {
            fabric,
            fanout,
            health,
            open: AtomicBool::new(false),
            activation: OnceLock::new(),
            command_process: false,
        }
    }

    /// 运维命令的进程不在集群里，本机订阅者又会随命令退出而中断：有缺省或 `every_process` 订阅者的事件在这里被拒绝。
    pub(crate) fn for_command_process(mut self, command_process: bool) -> Self {
        self.command_process = command_process;
        self
    }

    pub fn is_in_command_process(&self) -> bool {
        self.command_process
    }

    /// 全图 Active 之前必须拒绝准入：`ready()` 打开的 `open` 只表达本 plugin 自身状态，
    /// 早于全图启动屏障提交；没有绑定 activation 的路径（standalone 测试构造）视为一直 active，行为不变。
    pub fn bind_activation(&self, activation: PluginActivation) {
        let _ = self.activation.set(activation);
    }

    pub fn is_accepting(&self) -> bool {
        self.open.load(Ordering::Acquire)
            && !self.health.as_ref().is_some_and(PluginHealth::has_failed)
            && self.fabric.is_running()
            && self.fabric.is_accepting()
            && self
                .activation
                .get()
                .is_none_or(PluginActivation::is_active)
    }

    pub fn emit<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.require_accepting()?;
        let payload = encode_event(&event, kxed_fabric::MAX_PAYLOAD)?;
        self.emit_encoded(E::NAME, payload)
    }

    /// 本机 fanout 拿到的就是原始 payload，只有跨进程那一份字节套信封：进程内
    /// 收发的是同一个 binary，多一层编解码只是纯开销。
    #[doc(hidden)]
    pub fn emit_encoded(&self, name: &'static str, payload: Bytes) -> Result<(), Reject> {
        self.publish(name, payload, false)
    }

    /// facade 的 `ctx.emit` 用它把同一份 payload 投给缺省与 `every_process` 订阅者：不带 `.within` 时在 durable 记录接纳之后，
    /// 带 `.within` 时由调用方事务提交后执行的投递 Task 调用。
    #[doc(hidden)]
    pub fn emit_beside_durable(&self, name: &'static str, payload: Bytes) -> Result<(), Reject> {
        self.publish(name, payload, true)
    }

    fn publish(
        &self,
        name: &'static str,
        payload: Bytes,
        durable_published: bool,
    ) -> Result<(), Reject> {
        #[cfg(feature = "testing")]
        let recorded = payload.clone();
        let outcome = self.deliver(name, payload, durable_published);
        #[cfg(feature = "testing")]
        crate::testing::emitted(name, &recorded, &outcome);
        outcome
    }

    fn deliver(
        &self,
        name: &'static str,
        payload: Bytes,
        durable_published: bool,
    ) -> Result<(), Reject> {
        validate_payload(name, &payload)?;
        self.require_accepting()?;
        // 空 payload 也可能被 name 信封挤出 frame，帧长判定必须先于任何本机投递。
        let frame_len = event_frame_len(name.len(), payload.len()).ok_or(Reject::TooLarge)?;
        let route = self.fanout.route(name);
        let local = route.as_ref().map_or(&[][..], EventRoute::local);
        if !durable_published && !crate::durable_subscribers(name).is_empty() {
            self.durable_skipped(name);
        }
        if self.command_process {
            // 服务进程收不到这次发布：有订阅者要执行时按投递面关闭拒绝，不在命令进程里执行后报成成功。
            return local.is_empty().then_some(()).ok_or(Reject::Closed);
        }
        let delivered_locally = self.fanout.dispatch_local(name, local, payload.clone());
        let rejected_locally = !local.is_empty() && !delivered_locally;
        // 只有 `once` handler 时远端没有接收者，结局只看本机。
        if route.as_ref().is_some_and(EventRoute::once_only) {
            return if rejected_locally {
                Err(Reject::Busy)
            } else {
                Ok(())
            };
        }
        let topic = TopicId(Bytes::from_static(name.as_bytes()));
        // Fabric 只在有投递对端时构造帧：没调用说明没有任何对端能接纳，结局与 N=1 相同。
        let reached_peers = Cell::new(false);
        let encode = || {
            reached_peers.set(true);
            encode_event_frame(name, &payload)
        };
        let remote = match kxed_core::trace::current() {
            Some(trace) => self
                .fabric
                .traced(trace.to_bytes())
                .tell_topic_with(topic, KIND_EVENT, frame_len, encode),
            None => self
                .fabric
                .tell_topic_with(topic, KIND_EVENT, frame_len, encode),
        };
        // 本机已接纳时远端任何失败都按部分接纳返回 Ok：Err 会让调用方重发，本机 subscriber 重复执行。
        match remote {
            Err(_) if delivered_locally => Ok(()),
            Ok(()) if rejected_locally && !reached_peers.get() => Err(Reject::Busy),
            remote => remote,
        }
    }

    /// 跨进程入口。payload 形状是否兼容由订阅者解码判定，解不开的计入 `decode_reject_total`。
    pub fn accept(&self, name: &str, frame: Bytes) -> Result<(), Reject> {
        self.accept_traced(name, frame, None)
    }

    /// `trace` 是 envelope 携带的 emit 方上下文，本机 handler 的 span 以它为父节点。
    pub fn accept_traced(
        &self,
        name: &str,
        frame: Bytes,
        trace: Option<TraceContext>,
    ) -> Result<(), Reject> {
        if name.is_empty() || name.len() > u16::MAX as usize {
            return Err(Reject::NoRoute);
        }
        self.require_accepting()?;
        let Ok(decoded) = decode_event_frame(&frame) else {
            self.reject_frame(name, "frame");
            return Ok(());
        };
        if decoded.name != name {
            self.reject_frame(name, "name");
            return Ok(());
        }
        let Some(route) = self.fanout.route(name) else {
            return Ok(());
        };
        self.fanout
            .dispatch_remote(name, route.remote(), &decoded.payload, trace);
        Ok(())
    }

    /// service 级 emit 不执行 durable 订阅者，混合订阅时其余订阅者照常执行，所以必须单独留下信号。
    fn durable_skipped(&self, name: &str) {
        let metrics = self.fanout.metrics();
        metrics.record_durable_skipped(name);
        if let Some(suppressed) = metrics.admit_reject_log(name, RejectLog::DurableSkipped) {
            tracing::warn!(
                category = "delivery",
                status = "skipped",
                protocol = "event",
                event_name = name,
                suppressed,
                "event has durable subscribers that EventService::emit does not run; publish it with kxed's ctx.emit(event).await, which runs every subscriber"
            );
        }
    }

    /// 坏帧只由 Event 计数与告警：回 Err 会让 Fabric 再 warn 一次并计入表示容量淘汰的
    /// `kxed_fabric_inbound_drop_total`，而 tell 的发送方收不到这个结果。
    fn reject_frame(&self, name: &str, reason: &'static str) {
        let metrics = self.fanout.metrics();
        metrics.record_wire_reject();
        if let Some(suppressed) = metrics.admit_reject_log(name, RejectLog::Frame) {
            tracing::warn!(
                category = "decode",
                status = "rejected",
                protocol = "event",
                lifecycle = "decode",
                event_name = name,
                reason,
                suppressed,
                "event frame was not decodable as an event envelope"
            );
        }
    }

    pub fn metrics_snapshot(&self) -> EventMetricsSnapshot {
        self.fanout
            .metrics()
            .snapshot(self.fanout.in_flight_bytes())
    }

    pub fn render_metrics(&self) -> String {
        self.fanout.metrics().render(self.fanout.in_flight_bytes())
    }

    pub(crate) fn activate(&self) {
        self.open.store(true, Ordering::Release);
    }

    pub(crate) fn deactivate(&self) {
        self.open.store(false, Ordering::Release);
    }

    pub(crate) fn clear(&self) {
        self.fanout.clear();
    }

    fn require_accepting(&self) -> Result<(), Reject> {
        self.is_accepting().then_some(()).ok_or(Reject::Closed)
    }
}

impl Drop for EventService {
    fn drop(&mut self) {
        self.open.store(false, Ordering::Release);
    }
}

/// payload 上限按信封开销收窄：刚好满 `MAX_PAYLOAD` 的 event 套上 name
/// 之后会超帧，只有在这里就 fail-closed 才不会等到 fabric 才发现。
fn validate_payload(name: &str, payload: &Bytes) -> Result<(), Reject> {
    if name.is_empty() {
        return Err(Reject::NoRoute);
    }
    if name.len() > u16::MAX as usize || payload.len() > event_payload_limit(name.len()) {
        return Err(Reject::TooLarge);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fanout::SubscriberRunner;
    use crate::metrics::EventMetrics;
    use crate::{EventOn, EventOnOutcome, OnDelivery, OnFuture};
    use kxed_core::plugin::AppState;
    use kxed_core::AppCtx;
    use kxed_fabric::CountingHandler;
    use std::sync::Arc;

    fn handled<'a>(
        _payload: Bytes,
        _app: &'a AppCtx,
        _task: Option<&'a crate::DeliveryTask>,
    ) -> OnFuture<'a> {
        Box::pin(async { EventOnOutcome::Handled })
    }

    /// runner 不启动，队列只进不出，用来稳定地制造「本机订阅者全部拒收」。
    async fn single_process(
        name: &'static str,
        delivery: OnDelivery,
    ) -> (EventService, Vec<SubscriberRunner>) {
        let handler: &'static EventOn = Box::leak(Box::new(EventOn {
            event: name,
            handler: "service::tests::handled",
            delivery,
            call: handled,
        }));
        let metrics = Arc::new(EventMetrics::with_names([name].into_iter()));
        let app = AppCtx::new(AppState::default());
        let (fanout, runners) = EventFanout::from_handlers([handler], metrics, app);
        let fabric = FabricHandle::local_only(CountingHandler::new()).await;
        let service = EventService::new(fabric, fanout, None);
        service.activate();
        (service, runners)
    }

    fn emit_until_rejected(service: &EventService, name: &'static str) -> Reject {
        for _ in 0..100_000 {
            if let Err(reject) = service.emit_encoded(name, Bytes::from_static(b"x")) {
                return reject;
            }
        }
        panic!("the subscriber queue never filled up");
    }

    #[tokio::test]
    async fn single_process_reports_busy_when_every_local_subscriber_rejects() {
        for (name, delivery) in [
            ("service::tests::each", OnDelivery::EveryProcess),
            ("service::tests::once", OnDelivery::Once),
        ] {
            let (service, _runners) = single_process(name, delivery).await;
            assert_eq!(emit_until_rejected(&service, name), Reject::Busy);
            assert_eq!(service.metrics_snapshot().drop_total, 1, "{name}");
        }
    }

    #[tokio::test]
    async fn single_process_without_subscribers_accepts_the_emit() {
        let (service, _runners) =
            single_process("service::tests::other", OnDelivery::EveryProcess).await;
        let unheard = service.emit_encoded("service::tests::unheard", Bytes::from_static(b"x"));
        assert_eq!(unheard, Ok(()));
    }

    /// 命令进程里有缺省或 `every_process` 订阅者的事件被拒绝，不进本机队列；没有订阅者的事件照常接纳。
    #[tokio::test]
    async fn a_command_process_refuses_events_with_default_or_every_process_subscribers() {
        for (name, delivery) in [
            ("service::tests::command_each", OnDelivery::EveryProcess),
            ("service::tests::command_once", OnDelivery::Once),
        ] {
            let (service, _runners) = single_process(name, delivery).await;
            let service = service.for_command_process(true);
            for _ in 0..3 {
                let refused = service.emit_encoded(name, Bytes::from_static(b"x"));
                assert_eq!(refused, Err(Reject::Closed), "{name}");
            }
            assert_eq!(service.metrics_snapshot().drop_total, 0, "{name}");
            let unheard = service.emit_encoded("service::tests::command_unheard", Bytes::new());
            assert_eq!(unheard, Ok(()), "{name}");
        }
    }
}
