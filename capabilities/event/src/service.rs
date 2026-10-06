use crate::codec::event_postcard_bytes;
use crate::fanout::{EventFanout, EventRoute};
use crate::log_gate::RejectLog;
use crate::wire::{decode_event_frame, encode_event_frame, event_frame_len, event_payload_limit};
use crate::{Bytes, Event, EventMetricsSnapshot, Reject};
use kxed_core::plugin::{PluginActivation, PluginHealth};
use kxed_core::TraceContext;
use kxed_fabric::{FabricHandle, TopicId, KIND_EVENT};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub struct EventService {
    fabric: FabricHandle,
    fanout: EventFanout,
    health: Option<PluginHealth>,
    open: AtomicBool,
    activation: OnceLock<PluginActivation>,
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
        }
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
        let payload = event_postcard_bytes(&event)?;
        self.emit_encoded(E::IDENTITY, E::VERSION, payload)
    }

    /// 本机 fanout 拿到的就是原始 payload，只有跨进程那一份字节套信封：进程内
    /// 收发的是同一个 binary，版本恒等，多一层编解码只是纯开销。
    #[doc(hidden)]
    pub fn emit_encoded(
        &self,
        identity: &'static str,
        version: u32,
        payload: Bytes,
    ) -> Result<(), Reject> {
        validate_payload(identity, &payload)?;
        self.require_accepting()?;
        // 空 payload 也可能被 identity 信封挤出 frame，帧长判定必须先于任何本机投递。
        let frame_len =
            event_frame_len(identity.len(), version, payload.len()).ok_or(Reject::TooLarge)?;
        let route = self.fanout.route(identity);
        let delivered_locally = route.as_ref().is_some_and(|route| {
            self.fanout
                .dispatch_local(identity, route.local(), payload.clone())
        });
        if route.is_none() && !crate::durable_subscribers(identity).is_empty() {
            self.durable_skipped(identity);
        }
        // 只有 `once` handler 时远端没有接收者：与没有 peer 时一样返回 Ok，本机拒绝已经计入 drop 指标。
        if route.as_ref().is_some_and(EventRoute::once_only) {
            return Ok(());
        }
        let topic = TopicId(Bytes::from_static(identity.as_bytes()));
        let encode = || encode_event_frame(identity, version, &payload);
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
            remote => remote,
        }
    }

    /// 跨进程入口。identity 命中但 version 不匹配时丢弃并计数、限频写 warn，不按旧版本尽力解析：
    /// Event 是 fire-and-forget，发送方没有应答通道能承接拒绝，回错给本机 mailbox 救不回那一帧。
    pub fn accept(&self, identity: &str, frame: Bytes) -> Result<(), Reject> {
        self.accept_traced(identity, frame, None)
    }

    /// `trace` 是 envelope 携带的 emit 方上下文，本机 handler 的 span 以它为父节点。
    pub fn accept_traced(
        &self,
        identity: &str,
        frame: Bytes,
        trace: Option<TraceContext>,
    ) -> Result<(), Reject> {
        if identity.is_empty() || identity.len() > u16::MAX as usize {
            return Err(Reject::NoRoute);
        }
        self.require_accepting()?;
        let Ok(decoded) = decode_event_frame(&frame) else {
            self.reject_frame(identity, "frame");
            return Ok(());
        };
        if decoded.identity != identity {
            self.reject_frame(identity, "identity");
            return Ok(());
        }
        let Some(route) = self.fanout.route(identity) else {
            return Ok(());
        };
        if route.version != decoded.version {
            let metrics = self.fanout.metrics();
            metrics.record_version_mismatch(identity);
            if let Some(suppressed) = metrics.admit_reject_log(identity, RejectLog::Version) {
                tracing::warn!(
                    category = "delivery",
                    status = "rejected",
                    protocol = "event",
                    lifecycle = "version",
                    event_identity = identity,
                    suppressed,
                    "event frame carries a schema version this process does not serve"
                );
            }
            return Ok(());
        }
        self.fanout
            .dispatch_remote(identity, route.remote(), &decoded.payload, trace);
        Ok(())
    }

    /// 普通 emit 不执行 durable 订阅者；只有它们的 identity 走这里说明调用方多半该用 `emit_durable`。
    fn durable_skipped(&self, identity: &str) {
        let metrics = self.fanout.metrics();
        metrics.record_durable_skipped(identity);
        if let Some(suppressed) = metrics.admit_reject_log(identity, RejectLog::DurableSkipped) {
            tracing::warn!(
                category = "delivery",
                status = "skipped",
                protocol = "event",
                event_identity = identity,
                suppressed,
                "event has only durable subscribers; emit does not run them, use emit_durable"
            );
        }
    }

    /// 坏帧只由 Event 计数与告警：回 Err 会让 Fabric 再 warn 一次并计入表示容量淘汰的
    /// `kxed_fabric_inbound_drop_total`，而 tell 的发送方收不到这个结果。
    fn reject_frame(&self, identity: &str, reason: &'static str) {
        let metrics = self.fanout.metrics();
        metrics.record_wire_reject();
        if let Some(suppressed) = metrics.admit_reject_log(identity, RejectLog::Frame) {
            tracing::warn!(
                category = "decode",
                status = "rejected",
                protocol = "event",
                lifecycle = "decode",
                event_identity = identity,
                reason,
                suppressed,
                "event frame was not decodable as a versioned envelope"
            );
        }
    }

    pub fn metrics(&self) -> EventMetricsSnapshot {
        self.fanout.metrics().snapshot(self.fanout.inflight_bytes())
    }

    pub fn render_metrics(&self) -> String {
        self.fanout.metrics().render(self.fanout.inflight_bytes())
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

/// payload 上限按信封开销收窄：刚好满 `MAX_PAYLOAD` 的 event 套上 identity 与
/// version 之后会超帧，只有在这里就 fail-closed 才不会等到 fabric 才发现。
fn validate_payload(identity: &str, payload: &Bytes) -> Result<(), Reject> {
    if identity.is_empty() {
        return Err(Reject::NoRoute);
    }
    if identity.len() > u16::MAX as usize || payload.len() > event_payload_limit(identity.len()) {
        return Err(Reject::TooLarge);
    }
    Ok(())
}
