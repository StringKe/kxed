//! 代理会话对 owner 侧 attachment 的持有：从登记通道起到会话结束，任何退出路径都同步 tell 一次 Detach，包括 facade 在握手 ask 或帧循环的 await 点丢弃 handler future。

use super::channels::{ChannelReceiver, ChannelRegistration};
use crate::livecell::forward::{ForwardFailure, LcOp, LcReply, LivecellForward};
use crate::livecell::mesh::OwnerId;
use bytes::Bytes;
use kxed_livecell::Viewer;
use std::sync::Arc;

pub(super) struct AttachLease {
    forward: Arc<LivecellForward>,
    owner: OwnerId,
    registration: ChannelRegistration,
}

impl AttachLease {
    pub(super) fn channel(&self) -> u64 {
        self.registration.channel()
    }
}

/// Detach 必须是同步 tell：await 上的 ask 会连着被丢弃的 future 一起消失。
/// owner 对尚未附着的连接留墓碑，Connect 随后落地时直接拒绝；tell 丢失由 ttl 回收兜底。
impl Drop for AttachLease {
    fn drop(&mut self) {
        let _ = self
            .forward
            .tell_socket(self.owner, LcOp::Detach, self.channel(), Bytes::new());
    }
}

pub(super) type Handshake = (
    AttachLease,
    ChannelReceiver,
    Result<(LcReply, Bytes), ForwardFailure>,
);

/// 登记通道、准入并把浏览器首帧 ask 给 owner。租约先于 ask 建立：ask 期间 future 被丢弃时 owner 可能已经附着并起了推送泵，不能留到 ttl 才回收。
pub(super) async fn handshake(
    forward: &Arc<LivecellForward>,
    owner: OwnerId,
    viewer: &Viewer,
    raw: Vec<u8>,
) -> Option<Handshake> {
    let (registration, pushes) = forward.open_channel()?;
    let lease = AttachLease {
        forward: forward.clone(),
        owner,
        registration,
    };
    // 代理会话的限流 key 是本机通道号：不采信任何客户端 header，也不让全节点的代理会话挤在同一个桶里。
    let admission = forward.admit_session(lease.channel()).await.ok()?;
    let reply = forward
        .ask_socket(
            owner,
            LcOp::Connect,
            lease.channel(),
            viewer,
            Bytes::from(raw),
        )
        .await;
    drop(admission);
    Some((lease, pushes, reply))
}

#[cfg(test)]
mod tests;
