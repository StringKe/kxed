use super::PresenceRuntime;
use crate::fabric::{NodeId, Reject, TopicId, Uid};
use crate::presence::sync::MutexGuard;
use crate::presence::types::{Put, PRESENCE_TOPIC};
use bytes::Bytes;

/// 一次 presence 变更广播的结局。广播必须与 seq 分配同在 mutation 锁内，warn 与恢复请求却要等锁释放后由 [`Publication::settle`] 处理：应用的 tracing sink 可能阻塞，持锁写日志会让同进程全部 bind、unbind 与 evict 排队。
#[must_use = "settle the publication after releasing the mutation lock"]
pub(super) enum Publication {
    Delivered,
    Missed { kind: u16, missed: Vec<NodeId> },
    Rejected { kind: u16, reject: Reject },
}

impl Publication {
    pub(super) fn settle(self, runtime: &PresenceRuntime) {
        match self {
            Self::Delivered => {}
            Self::Missed { kind, missed } => {
                let peers = missed.len() as u64;
                if let Some(suppressed) = runtime.sync_health.record_delivery_miss(peers) {
                    tracing::warn!(
                        kind,
                        ?missed,
                        suppressed,
                        "presence mutation requires reconciliation"
                    );
                }
                runtime.request_peer_recovery(missed);
            }
            Self::Rejected { kind, reject } => {
                if let Some(suppressed) = runtime.sync_health.record_delivery_miss(1) {
                    tracing::warn!(
                        kind,
                        ?reject,
                        suppressed,
                        "presence mutation requires reconciliation"
                    );
                }
                runtime.request_recovery();
            }
        }
    }
}

impl PresenceRuntime {
    pub(super) fn local_put(&self, uid: Uid) -> Put {
        Put {
            uid,
            node: self.fabric.local_id().0,
            generation: self.fabric.local_generation(),
            seq: self.next_sequence(),
        }
    }

    /// 接收端按节点丢弃不大于已见 revision 的 seq，所以发布与 seq 分配必须在同一次 mutation 锁内：锁外发布时先分配的 seq 可能晚入出站队列，被对端静默丢弃到下一轮全量快照。
    /// 只有部分对端没入队时 topic tell 仍是 Ok，结局交给调用方在释放锁后只为漏投的对端请求权威快照。
    pub(super) fn publish_presence(
        &self,
        _mutation: &MutexGuard<'_, ()>,
        kind: u16,
        payload: Bytes,
    ) -> Publication {
        match self.fabric.tell_topic_missed(
            TopicId(Bytes::from_static(PRESENCE_TOPIC)),
            kind,
            payload,
        ) {
            Ok(missed) if missed.is_empty() => Publication::Delivered,
            Ok(missed) => Publication::Missed { kind, missed },
            Err(reject) => Publication::Rejected { kind, reject },
        }
    }
}
