use super::EventService;
use crate::event::log_gate::RejectLog;
use crate::event::wire::decode_event_frame;
use crate::event::{Bytes, Reject};
use kxed_core::TraceContext;

impl EventService {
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

    /// 坏帧只由 Event 计数与告警：回 Err 会让 Fabric 再 warn 一次并计入表示容量淘汰的 `kxed_fabric_inbound_drop_total`，而 tell 的发送方收不到这个结果。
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
}
