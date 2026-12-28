//! 认领扫描的到期下界：平时跳过早已投递完的索引键，定期全量扫描补漏。

use kxed_core::sync::Mutex;

const LOOKBACK_MS: i64 = 120_000;
/// 落在下界之前的待办最多等这么久就会被全量扫描捞到。
const FULL_SCAN_INTERVAL_MS: i64 = 120_000;

/// 已投递的行离开待投递索引后，旧索引键要等存储引擎压实才消失，从最早到期时刻扫起会反复跳过它们。
/// 下界只在一轮把到期的行扫空后才前移：有积压时停在原处，旧事件不会滑出范围而被同一分区的新事件抢先。
/// 首轮与每隔固定时间全量扫，接住下界之前才提交的行和持有者崩溃留下的旧租约。
#[derive(Debug, Default)]
pub struct DueScanWindow {
    state: Mutex<Option<Settled>>,
}

#[derive(Clone, Copy, Debug)]
struct Settled {
    from_ms: i64,
    full_scan_at_ms: i64,
    min_id: Option<i64>,
}

impl DueScanWindow {
    /// 本轮扫描的到期时刻下界，`None` 表示全量扫。
    pub fn lower_bound(&self, now_ms: i64) -> Option<i64> {
        self.settled_if_active(now_ms)
            .map(|settled| settled.from_ms)
    }

    /// 本轮扫描的主键安全下界（仅在有界窗口内有效），用于跳过早已投递完的旧同键索引墓碑。
    pub fn min_id_bound(&self, now_ms: i64) -> Option<i64> {
        self.settled_if_active(now_ms)
            .and_then(|settled| settled.min_id)
    }

    fn settled_if_active(&self, now_ms: i64) -> Option<Settled> {
        self.state.lock().filter(|settled| {
            let wait_ms = settled.full_scan_at_ms.saturating_sub(now_ms);
            // 时钟回拨会让剩余等待超过一个间隔，此时直接全量扫。
            wait_ms > 0 && wait_ms <= FULL_SCAN_INTERVAL_MS
        })
    }

    /// 以 `from_ms` 为下界的一轮候选数少于批量上限，即到期的行已扫空时调用。新下界让出一个租约时长，刚过期的租约仍在范围内。
    pub fn drained(&self, from_ms: Option<i64>, now_ms: i64, lease_ms: i64) {
        self.drained_with_min_id(from_ms, now_ms, lease_ms, None);
    }

    /// 同 [`Self::drained`]，并在全量扫排空时同步刷新安全主键下界 `min_id`。
    pub fn drained_with_min_id(
        &self,
        from_ms: Option<i64>,
        now_ms: i64,
        lease_ms: i64,
        new_min_id: Option<i64>,
    ) {
        let mut state = self.state.lock();
        let (full_scan_at_ms, min_id) = match (from_ms, *state) {
            (Some(_), Some(settled)) => (settled.full_scan_at_ms, new_min_id.or(settled.min_id)),
            _ => (now_ms.saturating_add(FULL_SCAN_INTERVAL_MS), new_min_id),
        };
        *state = Some(Settled {
            from_ms: now_ms
                .saturating_sub(LOOKBACK_MS)
                .saturating_sub(lease_ms.max(0)),
            full_scan_at_ms,
            min_id,
        });
    }
}
