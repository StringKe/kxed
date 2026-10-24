//! mesh socket 收发层：代理 ask/tell 封装、owner 侧 tell 分发与推送泵。
//! owner 产出的最终帧在这里分块、逐帧过 mesh。

mod sequence;
#[cfg(test)]
mod tests;

pub(crate) use sequence::{RelaySequencer, SeqVerdict};

use super::attach::PumpDeps;
use super::wire::{LcHeader, LcOp, LcReply};
use super::LivecellForward;
use crate::mesh::{LivecellMesh, MeshInbound, OwnerId};
use crate::metrics::{ForwardOp, ForwardOutcome, PushDrop};
use crate::socket::{frames_with, ChannelReceiver, ChannelRegistration, PROXY_THRESHOLD};
use bytes::Bytes;
use kxed_core::Reject;
use kxed_livecell::{LivecellRuntime, ServerMessage, Viewer};
use std::sync::Arc;
use std::time::{Duration, Instant};

impl LivecellForward {
    /// 带 WS 通道号的 ask：channel 非 0 表示来自接入节点的代理会话，
    /// owner 侧据此与 HTTP 转发的 LcMessage 信封分流。
    pub(crate) async fn ask_socket(
        &self,
        node: OwnerId,
        op: LcOp,
        channel: u64,
        viewer: &Viewer,
        payload: Bytes,
    ) -> Result<(super::wire::LcReply, Bytes), super::ForwardFailure> {
        let label = super::wire_op_label(op);
        let header = self.socket_header(op, channel, Some(viewer));
        let metadata = header.encode().map_err(super::ForwardFailure::Wire)?;
        let started = Instant::now();
        let result = self.mesh.ask(node, metadata, payload, self.timeout).await;
        self.metrics
            .record_forward_micros(label, started.elapsed().as_micros() as u64);
        let (reply_header, body) = result.map_err(super::ForwardFailure::Ask)?.into_parts();
        let reply =
            super::wire::LcReply::decode(&reply_header).map_err(super::ForwardFailure::Wire)?;
        Ok((reply, body))
    }

    /// 代理会话的通道登记。表满时连接只能被关闭，必须留下计数与日志，
    /// 否则浏览器反复重连而 /metrics 上没有任何拒绝信号。
    pub(crate) fn open_channel(&self) -> Option<(ChannelRegistration, ChannelReceiver)> {
        let opened = self.channels.register().ok();
        if opened.is_none() {
            if let Some(suppressed) = self.channel_warnings.admit() {
                tracing::warn!(target: "kxed::livecell", suppressed, "livecell proxy channel table is full");
            }
            self.metrics
                .record_forward(ForwardOp::Connect, ForwardOutcome::Overloaded);
        }
        opened
    }

    /// WS 代理回程的计量，与 HTTP 转发共用 forward_total：Stream 要等分块拉回
    /// 才有结论，由调用方在拉取之后记账。
    pub(crate) fn record_socket_reply(
        &self,
        op: LcOp,
        reply: &Result<(LcReply, Bytes), super::ForwardFailure>,
    ) {
        match reply {
            Ok((reply, _)) => self.record_reply(op, reply),
            Err(failure) => {
                tracing::debug!(target: "kxed::livecell", operation = ?op, "livecell forward ask failed");
                self.record_failure(op, failure);
            }
        }
    }

    /// 接入侧对 owner 回程的计数；Stream 要等分块拉回才有结论，由调用方记账。
    pub(crate) fn record_reply(&self, op: LcOp, reply: &LcReply) {
        if matches!(reply, LcReply::Stream { .. }) {
            return;
        }
        self.metrics.record_forward(
            super::wire_op_label(op),
            super::failure::reply_outcome(reply),
        );
    }

    /// 代理 keepalive 与 Detach 的空载 tell：尽力而为。Detach 丢失由 owner 侧 ttl 回收兜底，
    /// keepalive 丢到 ttl 耗尽时 owner 摘除 attachment 并回告，下一次 keepalive 也会再回告一次。
    pub(crate) fn tell_socket(
        &self,
        node: OwnerId,
        op: LcOp,
        channel: u64,
        payload: Bytes,
    ) -> Result<(), Reject> {
        let header = self.socket_header(op, channel, None);
        let metadata = header.encode().map_err(|_| Reject::TooLarge)?;
        self.mesh.tell(node, metadata, payload)
    }

    fn socket_header(&self, op: LcOp, channel: u64, viewer: Option<&Viewer>) -> LcHeader {
        let viewer = viewer.cloned().unwrap_or_else(Viewer::anonymous);
        LcHeader {
            channel,
            ..LcHeader::from_viewer(self.epoch, op, &viewer)
        }
    }

    /// 会话 kind 的 tell 分发：空载 Message 与外来 epoch 的 Detach 由 owner 处理，
    /// 带载荷 Message 与本机 epoch 的 Detach 是 owner 回推的帧与摘除回告（本机为接入节点）。
    /// Relay 走 fanout，其余 op 不走 tell。
    pub fn on_socket_tell(self: Arc<Self>, inbound: MeshInbound) -> Result<(), Reject> {
        let Ok(header) = LcHeader::decode(inbound.header()) else {
            return Ok(());
        };
        if header.op == LcOp::Relay {
            return crate::fanout::on_relay_tell(self, inbound);
        }
        let payload = inbound.payload().clone();
        let Some(source) = inbound.source() else {
            return Ok(());
        };
        match header.op {
            LcOp::Message if payload.is_empty() => {
                self.attachments
                    .keepalive(source, header.epoch, header.channel);
            }
            // owner 摘除 attachment 后按接入节点的 epoch 回告；epoch 不是本进程的就是旧进程的通道。
            LcOp::Detach if header.epoch == self.epoch => self.channels.vacate(header.channel),
            LcOp::Detach => {
                self.attachments
                    .detach(source, header.epoch, header.channel);
            }
            // owner 回推帧带的是本机在握手时发出的 epoch：不匹配即本进程重启前的
            // 旧 attachment 还在推，通道号已被新会话复用，投递会跨会话送达。
            LcOp::Message if header.epoch != self.epoch => {}
            LcOp::Message => {
                if let Ok(frame) = String::from_utf8(payload.to_vec()) {
                    self.channels.deliver(header.channel, frame);
                }
            }
            _ => {}
        }
        Ok(())
    }
}

/// 丢过推送之后没有新推送时，推送泵隔这么久自己补发一次 lagged，直到送出为止。
const LAGGED_RETRY: Duration = Duration::from_millis(500);

/// 推送泵：订阅 owner 的 session 扇出，把适用于当前 page 的推送编码成分块帧，
/// 逐帧 tell 回接入节点。tell 是尽力而为的：目标不可达或回推通道满时丢弃，
/// 与本地 broadcast 的 lagging 语义一致，浏览器靠重连与既有去重环恢复。
pub(crate) async fn push_pump(deps: PumpDeps) {
    let PumpDeps {
        runtime,
        mesh,
        epoch,
        target,
        channel,
        session,
        current_page,
        viewer,
        mut receiver,
        budget,
        metrics,
    } = deps;
    let send = |response: &ServerMessage| {
        let sent = send_frames(&runtime, &mesh, epoch, target, channel, response);
        if let Err(reason) = sent {
            metrics.record_push_drop(reason);
        }
        sent.is_ok()
    };
    let lagged = || kxed_livecell::Effect::Event {
        name: "livecell:realtime-lagged".to_string(),
        payload: serde_json::json!({}),
    };
    // 补发失败不另计 push_drop：被丢弃的那条推送已经计过。
    let resend_lagged = async || {
        let Ok(_permit) = budget.clone().try_acquire_owned() else {
            return false;
        };
        let page = current_page.settled().await;
        let Ok(response) = runtime
            .effect_response(&session, &page, &viewer, lagged())
            .await
        else {
            return false;
        };
        send_frames(&runtime, &mesh, epoch, target, channel, &response).is_ok()
    };
    let mut skipped = false;
    loop {
        let received = if skipped {
            match tokio::time::timeout(LAGGED_RETRY, receiver.recv()).await {
                Ok(received) => received,
                Err(_) => {
                    skipped = !resend_lagged().await;
                    continue;
                }
            }
        } else {
            receiver.recv().await
        };
        let push = match received {
            Ok(push) => push,
            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                skipped = true;
                continue;
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
        };
        let page = current_page.settled().await;
        if !push.applies_to(&page) {
            continue;
        }
        if push.is_lagged() {
            skipped = true;
            continue;
        }
        // 回推面自带配额：逐帧 tell 会与 Task/Resident 抢同一份 per-peer 信用，
        // 拿不到配额就整条丢弃并记账，下一条推送前或 LAGGED_RETRY 到期时先补一条 lagged。
        let Ok(_permit) = budget.clone().try_acquire_owned() else {
            metrics.record_push_drop(PushDrop::Budget);
            skipped = true;
            continue;
        };
        if skipped {
            let response = runtime
                .effect_response(&session, &page, &viewer, lagged())
                .await;
            skipped = !response.is_ok_and(|response| send(&response));
        }
        if let Ok(response) = runtime.push_response(&session, &page, &viewer, &push).await {
            skipped |= !send(&response);
        }
    }
}

/// 某一帧 tell 被拒即停发本条剩余帧：半条分块在接入节点无法重组，调用方
/// 据此在下一条推送前补 lagged。
fn send_frames(
    runtime: &LivecellRuntime,
    mesh: &Arc<dyn LivecellMesh>,
    epoch: [u8; 8],
    target: OwnerId,
    channel: u64,
    response: &ServerMessage,
) -> Result<(), PushDrop> {
    let body = runtime
        .encode_response(response)
        .map_err(|_| PushDrop::Encode)?;
    let json = String::from_utf8(body).map_err(|_| PushDrop::Encode)?;
    let frames = frames_with(PROXY_THRESHOLD, json, runtime.config().max_websocket_chunks)
        .map_err(|_| PushDrop::Encode)?;
    let header = LcHeader {
        channel,
        ..LcHeader::from_viewer(epoch, LcOp::Message, &Viewer::anonymous())
    };
    let metadata = header.encode().map_err(|_| PushDrop::Encode)?;
    for frame in frames {
        mesh.tell(target, metadata.clone(), Bytes::from(frame))
            .map_err(|_| PushDrop::Tell)?;
    }
    Ok(())
}
