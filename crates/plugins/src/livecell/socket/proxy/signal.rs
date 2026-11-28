//! 接入节点主动推给浏览器的重挂信号：owner 离开视图回 gone，owner 摘除 attachment 回 unavailable。

use super::TrackedPage;
use crate::livecell::forward::{gone_response_body, unavailable_response_body, LivecellForward};
use crate::livecell::socket::access::Access;
use crate::livecell::socket::chunks::send_body;
use bytes::Bytes;
use kxed_core::Ws;
use kxed_livecell::LivecellRuntime;
use std::sync::Arc;

pub(super) async fn owner_gone(
    socket: &Ws,
    access: &mut Access,
    runtime: &Arc<LivecellRuntime>,
    forward: &Arc<LivecellForward>,
    tracked: &TrackedPage,
) {
    if forward.is_recovery_enabled() {
        let body = gone_response_body(&tracked.page, tracked.revision, Some(&tracked.event_id));
        signal(socket, access, runtime, tracked, body).await;
    }
}

/// `answer` 为真时回显触发帧的 `event_id`，让浏览器的在途命令失败；否则是无应答的推送。
pub(super) async fn owner_vacated(
    socket: &Ws,
    access: &mut Access,
    runtime: &Arc<LivecellRuntime>,
    tracked: &TrackedPage,
    answer: bool,
) {
    let event_id = answer.then_some(tracked.event_id.as_str());
    let body = unavailable_response_body(&tracked.page, tracked.revision, event_id);
    signal(socket, access, runtime, tracked, body).await;
}

async fn signal(
    socket: &Ws,
    access: &mut Access,
    runtime: &Arc<LivecellRuntime>,
    tracked: &TrackedPage,
    body: Bytes,
) {
    if access
        .authorize(socket, runtime, tracked.echo())
        .await
        .is_ok()
    {
        let _ = send_body(socket, runtime.as_ref(), &body).await;
    }
}
