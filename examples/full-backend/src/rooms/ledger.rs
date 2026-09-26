use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Settlement {
    pub(super) round: u64,
    pub(super) amount: u64,
}

/// 结算回执可能迟到、重放或在提交报错后仍然到达，因此按回合精确记账：
/// `sealing` 是已封盘但未确认提交的回合，`outstanding` 是已提交待回执的回合。
#[derive(Default)]
pub(super) struct RoomLedger {
    round: u64,
    pending: u64,
    sealing: Option<Settlement>,
    outstanding: BTreeMap<u64, u64>,
    settled: u64,
}

impl RoomLedger {
    pub(super) fn score(&mut self, points: u64) {
        self.pending = self.pending.saturating_add(points);
    }

    /// 上一次提交失败时原样返回同一回合，同一幂等键下的重交才不会改写金额。
    pub(super) fn seal(&mut self) -> Option<Settlement> {
        if self.sealing.is_none() && self.pending > 0 {
            self.round += 1;
            self.sealing = Some(Settlement {
                round: self.round,
                amount: std::mem::take(&mut self.pending),
            });
        }
        self.sealing
    }

    pub(super) fn submitted(&mut self, round: u64) {
        if let Some(settlement) = self.sealing.take_if(|sealing| sealing.round == round) {
            self.outstanding.insert(settlement.round, settlement.amount);
        }
    }

    /// 金额取房间自己记下的值，回执里的 `amount` 只用于展示。
    pub(super) fn settle(&mut self, round: u64) {
        let amount = match self.sealing.take_if(|sealing| sealing.round == round) {
            Some(settlement) => Some(settlement.amount),
            None => self.outstanding.remove(&round),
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

    fn submit_all(ledger: &mut RoomLedger) -> Settlement {
        let settlement = ledger.seal().unwrap();
        ledger.submitted(settlement.round);
        settlement
    }

    #[test]
    fn failed_submission_is_resubmitted_unchanged() {
        let mut ledger = RoomLedger::default();
        ledger.score(7);
        let failed = ledger.seal().unwrap();
        ledger.score(3);
        let retried = ledger.seal().unwrap();
        assert_eq!(retried, failed);
        ledger.submitted(retried.round);
        let next = submit_all(&mut ledger);
        assert_eq!(next.amount, 3);
        ledger.settle(retried.round);
        ledger.settle(next.round);
        assert_eq!(ledger.snapshot(), (2, 0, 10));
    }

    #[test]
    fn late_settlement_counts_once_and_duplicates_are_ignored() {
        let mut ledger = RoomLedger::default();
        ledger.score(5);
        let first = submit_all(&mut ledger);
        ledger.score(6);
        let second = submit_all(&mut ledger);
        ledger.settle(second.round);
        ledger.settle(first.round);
        ledger.settle(first.round);
        ledger.settle(second.round);
        ledger.settle(99);
        assert_eq!(ledger.snapshot(), (2, 0, 11));
    }

    #[test]
    fn settlement_committed_despite_a_failed_submit_is_counted() {
        let mut ledger = RoomLedger::default();
        ledger.score(4);
        let unknown = ledger.seal().unwrap();
        ledger.settle(unknown.round);
        assert_eq!(ledger.seal(), None);
        assert_eq!(ledger.snapshot(), (1, 0, 4));
    }
}
