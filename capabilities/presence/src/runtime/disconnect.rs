use super::PresenceRuntime;
use crate::types::{SyncFrame, MAX_UID_BYTES, PRESENCE_TOPIC};
use bytes::Bytes;
use kxed_core::{CloseReason, ConnectionControl};
use kxed_fabric::{NodeId, Reject, TopicId, Uid, KIND_PRESENCE_SYNC};
use std::sync::atomic::Ordering;

impl PresenceRuntime {
    /// canonical route 只指向最后 bind 的进程，同一 uid 在别的进程上的连接收不到 push，
    /// 所以断开通知经 Presence 控制 topic 发给全部存活进程，每个进程只关自己持有的连接。
    pub fn disconnect_user(&self, uid: &Uid, reason: CloseReason) -> Result<usize, Reject> {
        if self.closed.load(Ordering::Acquire) {
            return Err(Reject::Closed);
        }
        if uid.0.len() > MAX_UID_BYTES {
            return Err(Reject::TooLarge);
        }
        let frame = SyncFrame::Disconnect {
            node: self.fabric.local_id().0,
            generation: self.fabric.local_generation(),
            seq: self.next_sequence(),
            uid: uid.clone(),
            code: reason.code(),
        };
        let payload = postcard::to_allocvec(&frame).map_err(|_| Reject::TooLarge)?;
        let closed = self.close_local(uid, reason);
        let topic = TopicId(Bytes::from_static(PRESENCE_TOPIC));
        let told = self
            .fabric
            .tell_topic_missed(topic, KIND_PRESENCE_SYNC, Bytes::from(payload));
        // 全部对端都没入队时 Fabric 返回具体原因（`PeerDead` 等）；对调用方都是同一件事：本机已关闭，重试即可。
        match told {
            Ok(missed) if missed.is_empty() => Ok(closed),
            Err(Reject::Closed) => Err(Reject::Closed),
            missed => {
                tracing::warn!(
                    ?missed,
                    closed,
                    "disconnect notice did not reach every live process"
                );
                Err(Reject::Busy)
            }
        }
    }

    /// 只有本机已经看到发送方换了代时才不执行：旧一代的决定由新一代自己负责。
    /// 本机还没观察到发送方（刚入网的进程立刻撤销）时照常关闭，发送方拿到的 `Ok` 才对应真实结果；多关一次只让客户端重连。
    pub(super) fn apply_disconnect(
        &self,
        node: NodeId,
        generation: u64,
        uid: &Uid,
        code: u16,
    ) -> Result<(), Reject> {
        let reason = CloseReason::from_code(code).ok_or(Reject::NoRoute)?;
        if self
            .live_generation(node)
            .is_some_and(|live| live != generation)
        {
            return Ok(());
        }
        let closed = self.close_local(uid, reason);
        if closed > 0 {
            tracing::info!(
                closed,
                code,
                "closed connections on a remote disconnect notice"
            );
        }
        Ok(())
    }

    /// sink 的 close 可能回调 Presence，这里不持有任何 Presence 锁。
    fn close_local(&self, uid: &Uid, reason: CloseReason) -> usize {
        let sinks = self.conns.sinks_of(uid);
        for sink in &sinks {
            sink.close_with(reason);
        }
        sinks.len()
    }
}

impl ConnectionControl for PresenceRuntime {
    fn disconnect_user(&self, uid: &Uid, reason: CloseReason) -> Result<usize, Reject> {
        PresenceRuntime::disconnect_user(self, uid, reason)
    }
}
