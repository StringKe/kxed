use super::PresenceRuntime;
use kxed_fabric::{NodeId, Reject};

/// 一次 presence 变更广播的结局。广播必须与 seq 分配同在 mutation 锁内，warn 与恢复请求
/// 却要等锁释放后由 [`Publication::settle`] 处理：应用的 tracing sink 可能阻塞，
/// 持锁写日志会让同进程全部 bind、unbind 与 evict 排队。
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
                if let Some(suppressed) = runtime.sync_health.delivery_missed(peers) {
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
                if let Some(suppressed) = runtime.sync_health.delivery_missed(1) {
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
