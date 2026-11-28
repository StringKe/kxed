use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// 在运行的异版本对端至少在每个重拨退避上限（5s）发起一次握手，连续两倍退避上限无新增拒绝即判定异版本节点已全部退场。
const MISMATCH_WINDOW: Duration = Duration::from_secs(10);

/// 跨 `HELLO_VERSION` 的进程互相拒绝，新进程只看得见同版本成员；它在自己的组里凑不齐 quorum、同时最近还在拒绝异版本入站时不声明就绪，避免负载均衡把流量导向一个孤立的少数派。
#[derive(Default)]
pub(crate) struct VersionSkew {
    state: Mutex<Sample>,
}

#[derive(Default)]
struct Sample {
    total: u64,
    last_increase: Option<Instant>,
}

impl VersionSkew {
    pub(crate) fn blocks(&self, total: u64, agreement_holds: bool, now: Instant) -> bool {
        let mut sample = self.state.lock();
        if total > sample.total {
            sample.total = total;
            sample.last_increase = Some(now);
        }
        !agreement_holds
            && sample
                .last_increase
                .is_some_and(|at| now.saturating_duration_since(at) < MISMATCH_WINDOW)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatches_without_quorum_block_until_old_peers_go_quiet() {
        let skew = VersionSkew::default();
        let start = Instant::now();
        assert!(!skew.blocks(0, false, start), "no mismatch seen yet");
        assert!(skew.blocks(3, false, start));
        assert!(skew.blocks(3, false, start + MISMATCH_WINDOW / 2));
        assert!(skew.blocks(5, false, start + MISMATCH_WINDOW));
        let quiet = start + MISMATCH_WINDOW * 2 + Duration::from_millis(1);
        assert!(
            !skew.blocks(5, false, quiet),
            "old peers stopped, new group recovers"
        );
    }

    #[test]
    fn a_new_group_with_quorum_is_ready_while_old_peers_remain() {
        let skew = VersionSkew::default();
        let now = Instant::now();
        assert!(skew.blocks(1, false, now));
        assert!(!skew.blocks(2, true, now));
    }
}
