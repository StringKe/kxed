//! 会话通知的跨节点路径：`notify` 按收件人经 relay tell 扇出到其余存活节点，各节点写自己持有的会话；
//! `notification_action` 按 session token 的 Pinned tag 单跳 ask 归属节点，owner 在本进程执行并回执。

use super::forward::{
    effect_to_value, InboundFailure, LcHeader, LcNotificationAction, LcNotify, LcOp, LcRelayBody,
    LcReply, LivecellForward, LC_INLINE_BYTES,
};
use crate::livecell::mesh::LivecellMesh;
use crate::livecell::metrics::LivecellMetrics;
use bytes::Bytes;
use kxed_livecell::{Effect, LivecellRuntime, RuntimeError, Viewer};
use remote::owner_failure;
use std::sync::Arc;

mod relay;
mod remote;

pub(crate) use relay::ForwardedSessions;

const RELAY_TARGET: &str = "notify";

/// 注入 `ClusterRelay::with_notify` 的闭包，tell 尽力而为，不 ack、不重传；只持有 mesh 与 metrics，避免通过转发器与 runtime 形成循环引用。
pub(crate) fn notify_relay(
    mesh: Arc<dyn LivecellMesh>,
    metrics: Arc<LivecellMetrics>,
    epoch: [u8; 8],
) -> impl Fn(&Viewer, &str, &str) + Send + Sync + 'static {
    move |to: &Viewer, level: &str, message: &str| {
        let local = mesh.local_owner();
        let peers: Vec<_> = mesh
            .live_owners()
            .into_iter()
            .filter(|owner| *owner != local)
            .collect();
        let Some(subject) = to.subject() else {
            return;
        };
        if peers.is_empty() {
            return;
        }
        let notify = LcNotify {
            guard: to.guard().map(str::to_string),
            subject: subject.to_string(),
            level: level.to_string(),
            message: relay::outbound_message(message.to_string()),
        };
        let header = LcHeader::from_viewer(epoch, LcOp::Relay, &Viewer::anonymous());
        let encoded = header.encode().ok().zip(
            serde_json::to_vec(&LcRelayBody::Notify(notify))
                .ok()
                .filter(|body| body.len() <= LC_INLINE_BYTES)
                .map(Bytes::from),
        );
        let Some((metadata, body)) = encoded else {
            for _ in &peers {
                metrics.record_relay(RELAY_TARGET, "rejected");
            }
            return;
        };
        for peer in peers {
            let outcome = match mesh.tell(peer, metadata.clone(), body.clone()) {
                Ok(()) => "sent",
                Err(_) => "rejected",
            };
            metrics.record_relay(RELAY_TARGET, outcome);
        }
    }
}

/// 入站：来源已由调用方核验为存活成员；只写本机会话，不再扇出。没有该收件人的会话时记 skipped。
pub(crate) fn deliver_notify(forward: &LivecellForward, notify: LcNotify) {
    let mut to = Viewer::authenticated(notify.subject);
    if let Some(guard) = notify.guard {
        to = to.with_guard(guard);
    }
    let message = peer_message(notify.message);
    let outcome = match forward
        .runtime()
        .notify_relayed(&to, &notify.level, &message)
    {
        Ok(0) => "skipped",
        Ok(_) => "delivered",
        Err(error) => {
            if let Some(suppressed) = forward.relay_warnings().admit() {
                tracing::warn!(target: "kxed::livecell", error = %error, suppressed, "livecell relayed notification rejected");
            }
            "rejected"
        }
    };
    forward.metrics().record_relay(RELAY_TARGET, outcome);
}

/// 富通知的图标与动作由发送节点剥离未通过本进程封印校验的片段后转发，接收节点对通过结构检查的片段重新封印，否则渲染时会被丢弃。
#[cfg(feature = "livecell-sdui")]
fn peer_message(message: String) -> String {
    use kxed_livecell::sdui::notification::reseal_peer_html;
    let (message, refused) = reseal_peer_html(&message, |fragment| {
        crate::livecell::fanout::check_markup(fragment).is_ok()
    });
    if refused > 0 {
        tracing::warn!(target: "kxed::livecell", refused, "forwarded notification HTML failed the markup check and was dropped");
    }
    message
}

#[cfg(not(feature = "livecell-sdui"))]
fn peer_message(message: String) -> String {
    message
}

/// owner 侧通知动作的 ask 入口：只在本进程执行，不再转交，membership 变化时也不会多跳。
pub(crate) async fn notification_action_reply(
    runtime: &LivecellRuntime,
    payload: &[u8],
) -> Result<(LcReply, Bytes), InboundFailure> {
    let request: LcNotificationAction =
        serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
    let action = runtime.notification_action_local(
        &request.session,
        &request.page,
        &request.id,
        request.close,
    );
    match action {
        Ok(effect) => effect_reply(&effect),
        Err(error) => owner_failure(error),
    }
}

/// 动作已在 owner 提交：回复编码失败或放不进单帧时只能如实报结果未知，不能退化成可重试的 Addressing。
fn effect_reply(effect: &Effect) -> Result<(LcReply, Bytes), InboundFailure> {
    let body = effect_to_value(effect)
        .ok()
        .and_then(|effect| serde_json::to_vec(&effect).ok())
        .filter(|body| body.len() <= LC_INLINE_BYTES);
    let Some(body) = body else {
        return owner_failure(RuntimeError::OutcomeUnknown);
    };
    let reply = LcReply::Inline {
        http_status: 200,
        session: None,
    };
    Ok((reply, Bytes::from(body)))
}

#[cfg(test)]
mod tests;
