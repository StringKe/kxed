use std::collections::BTreeMap;

/// 待回执回合经过这么多次 tick 仍无回执就按同一幂等键重交；
/// 覆盖 `SettleRoom` 的整个重试预算，正常在途的结算不会被重交。
const RESUBMIT_AFTER_TICKS: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settlement {
    pub(super) fence: u64,
    pub(super) round: u64,
    pub(super) amount: u64,
}

#[derive(Clone, Copy)]
struct Outstanding {
    amount: u64,
    resubmit_at: u64,
}

/// 结算回执可能迟到、重放或在提交报错后仍然到达，因此按 `(fence, round)` 精确记账：
/// `sealing` 是已封盘但未确认提交的回合，`outstanding` 是已提交待回执的回合。
/// 回合号每次激活从 1 重来，fence 把不同激活的同号回合区分开。
pub(super) struct RoomLedger {
    fence: u64,
    clock: u64,
    round: u64,
    pending: u64,
    sealing: Option<Settlement>,
    outstanding: BTreeMap<u64, Outstanding>,
    settled: u64,
}

impl RoomLedger {
    pub(super) fn new(fence: u64) -> Self {
        Self {
            fence,
            clock: 0,
            round: 0,
            pending: 0,
            sealing: None,
            outstanding: BTreeMap::new(),
            settled: 0,
        }
    }

    pub(super) fn score(&mut self, points: u64) {
        self.pending = self.pending.saturating_add(points);
    }

    /// 上一次提交失败时原样返回同一回合，同一幂等键下的重交才不会改写金额。
    pub(super) fn seal(&mut self) -> Option<Settlement> {
        if self.sealing.is_none() && self.pending > 0 {
            self.round += 1;
            self.sealing = Some(Settlement {
                fence: self.fence,
                round: self.round,
                amount: std::mem::take(&mut self.pending),
            });
        }
        self.sealing
    }

    pub(super) fn submitted(&mut self, round: u64) {
        if let Some(settlement) = self.sealing.take_if(|sealing| sealing.round == round) {
            let resubmit_at = self.clock.saturating_add(RESUBMIT_AFTER_TICKS);
            self.outstanding.insert(
                settlement.round,
                Outstanding {
                    amount: settlement.amount,
                    resubmit_at,
                },
            );
        }
    }

    /// 每次 tick 调用一次，最多返回一个超期未回执的回合供重交。结算 Task 失败后
    /// 同一幂等键在结果保留期内只返回旧句柄，保留期过后才会真正重跑，所以要周期重交。
    pub(super) fn advance(&mut self) -> Option<Settlement> {
        self.clock = self.clock.saturating_add(1);
        let clock = self.clock;
        let (&round, entry) = self
            .outstanding
            .iter_mut()
            .find(|(_, entry)| entry.resubmit_at <= clock)?;
        entry.resubmit_at = clock.saturating_add(RESUBMIT_AFTER_TICKS);
        Some(Settlement {
            fence: self.fence,
            round,
            amount: entry.amount,
        })
    }

    /// 金额取房间自己记下的值，回执里的 `amount` 只用于展示；其他激活的回执不入账。
    pub(super) fn settle(&mut self, fence: u64, round: u64) {
        if fence != self.fence {
            return;
        }
        let amount = match self.sealing.take_if(|sealing| sealing.round == round) {
            Some(settlement) => Some(settlement.amount),
            None => self.outstanding.remove(&round).map(|entry| entry.amount),
        };
        if let Some(amount) = amount {
            self.settled = self.settled.saturating_add(amount);
        }
    }

    pub(super) fn snapshot(&self) -> (u64, u64, u64) {
        (self.round, self.pending, self.settled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FENCE: u64 = 7;

    fn submit_all(ledger: &mut RoomLedger) -> Settlement {
        let settlement = ledger.seal().unwrap();
        ledger.submitted(settlement.round);
        settlement
    }

    #[test]
    fn failed_submission_is_resubmitted_unchanged() {
        let mut ledger = RoomLedger::new(FENCE);
        ledger.score(7);
        let failed = ledger.seal().unwrap();
        ledger.score(3);
        let retried = ledger.seal().unwrap();
        assert_eq!(retried, failed);
        ledger.submitted(retried.round);
        let next = submit_all(&mut ledger);
        assert_eq!(next.amount, 3);
        ledger.settle(FENCE, retried.round);
        ledger.settle(FENCE, next.round);
        assert_eq!(ledger.snapshot(), (2, 0, 10));
    }

    #[test]
    fn late_settlement_counts_once_and_duplicates_are_ignored() {
        let mut ledger = RoomLedger::new(FENCE);
        ledger.score(5);
        let first = submit_all(&mut ledger);
        ledger.score(6);
        let second = submit_all(&mut ledger);
        ledger.settle(FENCE, second.round);
        ledger.settle(FENCE, first.round);
        ledger.settle(FENCE, first.round);
        ledger.settle(FENCE, second.round);
        ledger.settle(FENCE, 99);
        assert_eq!(ledger.snapshot(), (2, 0, 11));
    }

    #[test]
    fn settlement_committed_despite_a_failed_submit_is_counted() {
        let mut ledger = RoomLedger::new(FENCE);
        ledger.score(4);
        let unknown = ledger.seal().unwrap();
        ledger.settle(FENCE, unknown.round);
        assert_eq!(ledger.seal(), None);
        assert_eq!(ledger.snapshot(), (1, 0, 4));
    }

    #[test]
    fn receipt_from_another_activation_is_not_counted() {
        let mut previous = RoomLedger::new(FENCE);
        previous.score(9);
        let stale = submit_all(&mut previous);
        let mut current = RoomLedger::new(FENCE + 1);
        current.score(2);
        let own = submit_all(&mut current);
        assert_eq!(own.round, stale.round);
        assert_ne!(own.fence, stale.fence);
        current.settle(stale.fence, stale.round);
        assert_eq!(current.snapshot(), (1, 0, 0));
        current.settle(own.fence, own.round);
        assert_eq!(current.snapshot(), (1, 0, 2));
    }

    #[test]
    fn unanswered_round_is_resubmitted_until_its_receipt_arrives() {
        let mut ledger = RoomLedger::new(FENCE);
        ledger.score(5);
        let submitted = submit_all(&mut ledger);
        let due: Vec<_> = (0..RESUBMIT_AFTER_TICKS)
            .filter_map(|_| ledger.advance())
            .collect();
        assert_eq!(due, vec![submitted]);
        let again: Vec<_> = (0..RESUBMIT_AFTER_TICKS)
            .filter_map(|_| ledger.advance())
            .collect();
        assert_eq!(again, vec![submitted]);
        ledger.settle(FENCE, submitted.round);
        assert!((0..2 * RESUBMIT_AFTER_TICKS).all(|_| ledger.advance().is_none()));
        assert_eq!(ledger.snapshot(), (1, 0, 5));
    }
}
