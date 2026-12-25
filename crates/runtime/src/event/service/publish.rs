use super::EventService;
use crate::event::codec::encode_event;
use crate::event::context::current_event_hop_depth;
use crate::event::fanout::EventRoute;
use crate::event::metrics::RejectLog;
use crate::event::wire::{encode_event_frame, event_frame_len, event_payload_limit};
use crate::event::{Bytes, Event, Reject};
use crate::fabric::{KIND_EVENT, TopicId};
use std::cell::Cell;

impl EventService {
    pub fn emit<E: Event>(&self, event: E) -> Result<(), Reject> {
        self.require_accepting()?;
        let payload = encode_event(&event, crate::fabric::MAX_PAYLOAD)?;
        self.emit_encoded(E::NAME, payload)
    }

    /// 本机 fanout 拿到的就是原始 payload，只有跨进程那一份字节套信封：进程内收发的是同一个 binary，多一层编解码只是纯开销。
    #[doc(hidden)]
    pub fn emit_encoded(&self, name: &'static str, payload: Bytes) -> Result<(), Reject> {
        self.publish(name, payload, false)
    }

    /// facade 的 `ctx.emit` 用它把同一份 payload 投给缺省与 `every_process` 订阅者：不带 `.within` 时在 durable 记录接纳之后调用，带 `.within` 时由调用方事务提交后执行的投递 Task 调用。
    #[doc(hidden)]
    pub fn emit_beside_durable(&self, name: &'static str, payload: Bytes) -> Result<(), Reject> {
        self.publish(name, payload, true)
    }

    /// 仅投递当前进程内订阅者（不向远端集群节点广播，不触发 durable 持久化），供 `RuntimeDeliveryMode::LocalOnly` 使用。
    #[doc(hidden)]
    pub fn emit_local_only(&self, name: &'static str, payload: Bytes) -> Result<(), Reject> {
        validate_payload(name, &payload)?;
        self.require_accepting()?;
        let hop_depth = current_event_hop_depth();
        if hop_depth >= self.max_hops {
            tracing::warn!(
                event_name = name,
                hop_depth,
                max_hops = self.max_hops,
                "local-only event fanout blocked by anti-amplification hop limit"
            );
            return Err(Reject::NoRoute);
        }
        let _ = event_frame_len(name.len(), payload.len()).ok_or(Reject::TooLarge)?;
        let route = self.fanout.route(name);
        let local = route.as_ref().map_or(&[][..], EventRoute::local);
        if self.command_process {
            return local.is_empty().then_some(()).ok_or(Reject::Closed);
        }
        let delivered_locally = self.fanout.dispatch_local(name, local, payload);
        if !local.is_empty() && !delivered_locally {
            Err(Reject::Busy)
        } else {
            Ok(())
        }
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
        crate::event::testing::emitted(name, &recorded, &outcome);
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
        let hop_depth = current_event_hop_depth();
        if hop_depth >= self.max_hops {
            tracing::warn!(
                event_name = name,
                hop_depth,
                max_hops = self.max_hops,
                "event fanout blocked by anti-amplification hop limit"
            );
            return Err(Reject::NoRoute);
        }
        // 空 payload 也可能被 name 信封挤出 frame，帧长判定必须先于任何本机投递。
        let frame_len = event_frame_len(name.len(), payload.len()).ok_or(Reject::TooLarge)?;
        let route = self.fanout.route(name);
        let local = route.as_ref().map_or(&[][..], EventRoute::local);
        if !durable_published && !crate::event::durable_subscribers(name).is_empty() {
            self.durable_skip(name);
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

    /// service 级 emit 不执行 durable 订阅者，混合订阅时其余订阅者照常执行，所以必须单独留下信号。
    fn durable_skip(&self, name: &str) {
        let metrics = self.fanout.metrics();
        metrics.record_durable_skip(name);
        if let Some(suppressed) = metrics.admit_reject_log(name, RejectLog::DurableSkip) {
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
}

/// payload 上限按信封开销收窄：刚好满 `MAX_PAYLOAD` 的 event 套上 name 之后会超帧，只有在这里就 fail-closed 才不会等到 fabric 才发现。
fn validate_payload(name: &str, payload: &Bytes) -> Result<(), Reject> {
    if name.is_empty() {
        return Err(Reject::NoRoute);
    }
    if name.len() > u16::MAX as usize || payload.len() > event_payload_limit(name.len()) {
        return Err(Reject::TooLarge);
    }
    Ok(())
}
