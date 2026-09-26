//! R10 调用结果的计数与接管时刻判定。

use std::time::Duration;

/// `PLACEMENT_PROBE_SILENCE`：经静默排除的接管不可能早于它。
pub(super) const PROBE_SILENCE: Duration = Duration::from_secs(15);

/// 接任者第一次成功执行的时间范围，均相对切断时刻。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Takeover {
    pub sent_ms: u128,
    pub received_ms: u128,
}

/// 按执行者 pid 计数：经多数派进程转发给被隔离 owner 执行的调用仍算被隔离一侧。
#[derive(Default)]
pub(super) struct Tally {
    pub isolated_executed: u32,
    pub isolated_after_takeover: u32,
    pub takeover: Option<Takeover>,
    pub successor: Option<u32>,
    pub refused: u32,
    pub unknown: u32,
}

impl Tally {
    /// `sent` 与 `received` 是这次调用发出与收到应答时距切断的时长。
    pub(super) fn executed(&mut self, pid: u32, owner: u32, sent: Duration, received: Duration) {
        if pid == owner {
            self.isolated_executed += 1;
            if self.takeover.is_some() {
                self.isolated_after_takeover += 1;
            }
            return;
        }
        self.successor = Some(pid);
        self.takeover.get_or_insert(Takeover {
            sent_ms: sent.as_millis(),
            received_ms: received.as_millis(),
        });
    }

    /// 经静默排除的场景里接管早于 `PROBE_SILENCE` 即失败，返回违规的接管下界。
    pub(super) fn early_takeover(&self, via_silence: bool) -> Option<u128> {
        let takeover = self.takeover?;
        (via_silence && takeover.sent_ms < PROBE_SILENCE.as_millis()).then_some(takeover.sent_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: u32 = 1;
    const SUCCESSOR: u32 = 2;

    fn secs(value: f64) -> Duration {
        Duration::from_secs_f64(value)
    }

    #[test]
    fn a_takeover_executed_before_the_silence_bound_fails_even_if_its_reply_arrives_after() {
        let mut tally = Tally::default();
        tally.executed(SUCCESSOR, OWNER, secs(12.0), secs(16.0));
        assert_eq!(tally.early_takeover(true), Some(12_000));
    }

    #[test]
    fn a_takeover_sent_after_the_silence_bound_passes() {
        let mut tally = Tally::default();
        tally.executed(SUCCESSOR, OWNER, secs(15.2), secs(15.4));
        assert_eq!(tally.early_takeover(true), None);
        assert_eq!(
            tally.takeover,
            Some(Takeover {
                sent_ms: 15_200,
                received_ms: 15_400
            })
        );
    }

    #[test]
    fn gossip_driven_takeovers_are_not_bound_by_the_silence_window() {
        let mut tally = Tally::default();
        tally.executed(SUCCESSOR, OWNER, secs(2.0), secs(2.1));
        assert_eq!(tally.early_takeover(false), None);
    }

    #[test]
    fn the_isolated_owner_executing_after_the_first_successor_call_is_counted() {
        let mut tally = Tally::default();
        tally.executed(OWNER, OWNER, secs(1.0), secs(1.1));
        tally.executed(SUCCESSOR, OWNER, secs(16.0), secs(16.1));
        tally.executed(OWNER, OWNER, secs(16.2), secs(16.3));
        assert_eq!(tally.isolated_executed, 2);
        assert_eq!(tally.isolated_after_takeover, 1);
        assert_eq!(tally.successor, Some(SUCCESSOR));
    }
}
