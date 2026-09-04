//! KIND_LIVEWIRE 的 mesh socket 收发层：代理 ask/tell 封装、owner 侧 tell
//! 分发与推送泵。owner 产出的最终帧在这里分块、逐帧过 mesh。

use super::attach::PumpDeps;
use super::wire::{LwHeader, LwOp, LW_VERSION};
use super::LivewireForward;
use crate::plugins::livewire::socket::{frames_with, PROXY_THRESHOLD};
use bytes::Bytes;
use kxed_fabric::{Dest, EnvelopeParts, NodeId, Reject, KIND_LIVEWIRE};
use kxed_livewire::{LivewireRuntime, ServerMessage, Viewer};
use std::sync::Arc;
use std::time::Instant;

impl LivewireForward {
    /// 带 WS 通道号的 ask：channel 非 0 表示来自接入节点的代理会话，
    /// owner 侧据此与 HTTP 转发的 LwMessage 信封分流。
    pub(crate) async fn ask_socket(
        &self,
        node: NodeId,
        op: LwOp,
        channel: u64,
        viewer: &Viewer,
        payload: Bytes,
    ) -> Result<(super::wire::LwReply, Bytes), super::ForwardFailure> {
        let label = super::wire_op_label(op);
        let header = self.socket_header(op, channel, Some(viewer));
        let metadata = header.encode().map_err(super::ForwardFailure::Wire)?;
        let started = Instant::now();
        let result = self
            .fabric
            .ask_segmented(
                Dest::Node(node),
                KIND_LIVEWIRE,
                metadata,
                payload,
                self.timeout,
            )
            .await;
        self.metrics
            .record_forward_micros(label, started.elapsed().as_micros() as u64);
        let parts = result.map_err(super::ForwardFailure::Ask)?;
        let reply =
            super::wire::LwReply::decode(parts.metadata()).map_err(super::ForwardFailure::Wire)?;
        Ok((reply, parts.into_parts().1))
    }

    /// 代理 keepalive 与 Detach 的空载 tell：尽力而为，失败只代表 attachment
    /// 将由 owner 侧 ttl 回收，接入节点不需要感知。
    pub(crate) fn tell_socket(
        &self,
        node: NodeId,
        op: LwOp,
        channel: u64,
        payload: Bytes,
    ) -> Result<(), Reject> {
        let header = self.socket_header(op, channel, None);
        let metadata = header.encode().map_err(|_| Reject::TooLarge)?;
        self.fabric
            .tell_segmented(Dest::Node(node), KIND_LIVEWIRE, metadata, payload)
    }

    fn socket_header(&self, op: LwOp, channel: u64, viewer: Option<&Viewer>) -> LwHeader {
        LwHeader {
            version: LW_VERSION,
            epoch: self.epoch,
            op,
            channel,
            subject: viewer.and_then(|viewer| viewer.subject().map(str::to_string)),
            tenant: viewer.and_then(|viewer| viewer.tenant().map(str::to_string)),
        }
    }

    /// KIND_LIVEWIRE 的 tell 分发：空载 Message 是接入节点的 keepalive、
    /// Detach 是浏览器关闭后的收尾（本机为 owner），带载荷 Message 是 owner
    /// 推送泵回推的帧（本机为接入节点），Relay 走 fanout，其余 op 不走 tell。
    pub(crate) fn on_socket_tell(self: Arc<Self>, parts: EnvelopeParts) -> Result<(), Reject> {
        let Ok(header) = LwHeader::decode(parts.metadata()) else {
            return Ok(());
        };
        if header.op == LwOp::Relay {
            return crate::plugins::livewire::fanout::on_relay_tell(self, parts);
        }
        let envelope = parts.envelope();
        let payload = envelope.payload.clone();
        let Some(source) = envelope.source else {
            return Ok(());
        };
        match header.op {
            LwOp::Message if payload.is_empty() => {
                self.attachments
                    .keepalive(source, header.epoch, header.channel);
            }
            LwOp::Detach => {
                self.attachments
                    .detach(source, header.epoch, header.channel);
            }
            // owner 回推帧带的是本机在握手时发出的 epoch：不匹配即本进程重启前的
            // 旧 attachment 还在推，通道号已被新会话复用，投递会跨会话送达。
            LwOp::Message if header.epoch != self.epoch => {}
            LwOp::Message => {
                if let Ok(frame) = String::from_utf8(payload.to_vec()) {
                    self.channels.deliver(header.channel, frame);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// 推送泵：订阅 owner 的 session 扇出，把适用于当前 page 的推送编码成分块帧，
/// 逐帧 tell 回接入节点。tell 是尽力而为的：目标不可达或回推通道满时丢弃，
/// 与本地 broadcast 的 lagging 语义一致，浏览器靠重连与既有去重环恢复。
pub(crate) async fn push_pump(deps: PumpDeps) {
    let PumpDeps {
        runtime,
        fabric,
        epoch,
        target,
        channel,
        session,
        current_page,
        viewer,
        mut receiver,
        budget,
    } = deps;
    let mut skipped = false;
    loop {
        let push = match receiver.recv().await {
            Ok(push) => push,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                skipped = true;
                continue;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        };
        let page = current_page.lock().expect("Livewire current page").clone();
        if !push.applies_to(&page) {
            continue;
        }
        // 回推面自带配额：逐帧 tell 会与 Task/Resident 抢同一份 per-peer 信用，
        // 拿不到配额就整条丢弃并记账，下一次成功时先补一条 lagged。
        let Ok(_permit) = budget.clone().try_acquire_owned() else {
            skipped = true;
            continue;
        };
        if skipped {
            let lagged = runtime
                .effect_response(
                    &session,
                    &page,
                    &viewer,
                    kxed_livewire::Effect::Event {
                        name: "livewire:realtime-lagged".to_string(),
                        payload: serde_json::json!({}),
                    },
                )
                .await;
            if let Ok(response) = lagged {
                send_frames(&runtime, &fabric, epoch, target, channel, &response);
            }
            skipped = false;
        }
        if let Ok(response) = runtime.push_response(&session, &page, &viewer, &push).await {
            send_frames(&runtime, &fabric, epoch, target, channel, &response);
        }
    }
}

fn send_frames(
    runtime: &LivewireRuntime,
    fabric: &crate::FabricHandle,
    epoch: [u8; 8],
    target: NodeId,
    channel: u64,
    response: &ServerMessage,
) {
    let Ok(body) = runtime.encode_response(response) else {
        return;
    };
    let Ok(json) = String::from_utf8(body) else {
        return;
    };
    let Ok(frames) = frames_with(PROXY_THRESHOLD, json, runtime.config().max_websocket_chunks)
    else {
        return;
    };
    for frame in frames {
        let header = LwHeader {
            version: LW_VERSION,
            epoch,
            op: LwOp::Message,
            channel,
            subject: None,
            tenant: None,
        };
        let Ok(metadata) = header.encode() else {
            return;
        };
        let _ = fabric.tell_segmented(
            Dest::Node(target),
            KIND_LIVEWIRE,
            metadata,
            Bytes::from(frame),
        );
    }
}
