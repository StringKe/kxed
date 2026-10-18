//! 会话通知（notify / notification_action）的跨节点转交：应用侧经 engine 的 `SessionRelay`
//! 按 Pinned tag 单跳 ask 归属节点，owner 侧在本进程执行 engine 调用并回执。

use super::forward::{
    effect_to_value, InboundFailure, LcNotificationAction, LcNotify, LcOp, LcReply, LC_INLINE_BYTES,
};
use bytes::Bytes;
use kxed_livecell::{Effect, LivecellRuntime, RuntimeError};
use remote::owner_failure;

mod relay;
mod remote;

pub(crate) use relay::ForwardedSessions;

/// owner 侧 session 扇出的 ask 入口：Notify 执行 engine notify 并回传生成的
/// NotificationRecord；NotificationAction 执行 engine notification_action 并回传 Effect。
/// 两者都只在本进程执行，不再转交，membership 变化时也不会多跳。
pub(crate) async fn session_reply(
    runtime: &LivecellRuntime,
    op: LcOp,
    payload: &[u8],
) -> Result<(LcReply, Bytes), InboundFailure> {
    match op {
        LcOp::Notify => notify_reply(runtime, payload).await,
        _ => notification_action_reply(runtime, payload).await,
    }
}

async fn notify_reply(
    runtime: &LivecellRuntime,
    payload: &[u8],
) -> Result<(LcReply, Bytes), InboundFailure> {
    let request: LcNotify = serde_json::from_slice(payload).map_err(|_| InboundFailure::Payload)?;
    let message = peer_message(request.message);
    match runtime.notify_local(&request.session, request.level, message) {
        Ok(notification) => {
            let body = serde_json::json!({
                "id": notification.id,
                "level": notification.level,
                "message": notification.message,
                "read": notification.read,
            });
            let body = serde_json::to_vec(&body).map_err(|_| InboundFailure::Payload)?;
            Ok(inline_ok(body))
        }
        Err(error) => owner_failure(error),
    }
}

/// 富通知的图标与动作由发送节点剥掉本进程验不过的片段后转来，owner 对通过结构检查的片段
/// 重新封印，否则 owner 渲染时按进程本地封印丢掉它们。
#[cfg(feature = "sdui")]
fn peer_message(message: String) -> String {
    use kxed_livecell_sdui::notification::reseal_peer_html;
    let (message, refused) = reseal_peer_html(&message, |fragment| {
        crate::fanout::check_markup(fragment).is_ok()
    });
    if refused > 0 {
        tracing::warn!(target: "kxed::livecell", refused, "forwarded notification HTML failed the markup check and was dropped");
    }
    message
}

#[cfg(not(feature = "sdui"))]
fn peer_message(message: String) -> String {
    message
}

fn inline_ok(body: Vec<u8>) -> (LcReply, Bytes) {
    let reply = LcReply::Inline {
        http_status: 200,
        session: None,
    };
    (reply, Bytes::from(body))
}

async fn notification_action_reply(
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

/// 动作已在 owner 提交：回复放不进单帧时只能如实报结果未知，不能退化成可重试的 Addressing。
fn effect_reply(effect: &Effect) -> Result<(LcReply, Bytes), InboundFailure> {
    let effect = effect_to_value(effect).map_err(|_| InboundFailure::Payload)?;
    let body = serde_json::to_vec(&effect).map_err(|_| InboundFailure::Payload)?;
    if body.len() > LC_INLINE_BYTES {
        return owner_failure(RuntimeError::OutcomeUnknown);
    }
    Ok(inline_ok(body))
}

#[cfg(test)]
mod tests;
