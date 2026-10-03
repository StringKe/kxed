use super::client::Snapshot;
use std::collections::BTreeMap;

/// 一段投递里每个房间收下的分与结局未知的分。未知分不重发，因为 owner 可能已经入账。
#[derive(Debug, Default)]
pub struct Tally {
    accepted: BTreeMap<String, u64>,
    unknown: BTreeMap<String, u64>,
    unknown_calls: usize,
}

impl Tally {
    pub fn accept(&mut self, room: &str, points: u64) {
        *self.accepted.entry(room.to_owned()).or_default() += points;
    }

    pub fn unknown(&mut self, room: &str, points: u64) {
        *self.unknown.entry(room.to_owned()).or_default() += points;
        self.unknown_calls += 1;
    }

    pub fn unknown_calls(&self) -> usize {
        self.unknown_calls
    }

    fn accepted_for(&self, room: &str) -> u64 {
        self.accepted.get(room).copied().unwrap_or(0)
    }

    fn unknown_for(&self, room: &str) -> u64 {
        self.unknown.get(room).copied().unwrap_or(0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub same: bool,
    pub low: u64,
    pub high: u64,
}

/// 同一激活上 settled 落在 `[上次 + 收下, 上次 + 收下 + 未知]`；换了激活时 carried 与未知分
/// 都只可能留在旧激活里，新激活恰好等于本窗口收下的分。
pub fn bounds(
    room: &str,
    previous: Option<Snapshot>,
    fence: u64,
    carried: &Tally,
    window: &Tally,
) -> Bounds {
    match previous.filter(|previous| previous.fence == fence) {
        Some(previous) => {
            let low = previous.settled + carried.accepted_for(room) + window.accepted_for(room);
            Bounds {
                same: true,
                low,
                high: low + carried.unknown_for(room) + window.unknown_for(room),
            }
        }
        None => {
            let low = window.accepted_for(room);
            Bounds {
                same: false,
                low,
                high: low,
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Settled,
    Waiting,
    Duplicate,
}

pub fn verdict(bounds: Bounds, now: Snapshot) -> Verdict {
    if now.settled > bounds.high {
        Verdict::Duplicate
    } else if now.pending == 0 && now.settled >= bounds.low {
        Verdict::Settled
    } else {
        Verdict::Waiting
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(fence: u64, pending: u64, settled: u64) -> Snapshot {
        Snapshot {
            round: 1,
            pending,
            settled,
            fence,
        }
    }

    fn tallies() -> (Tally, Tally) {
        let mut carried = Tally::default();
        carried.accept("a", 4);
        let mut window = Tally::default();
        window.accept("a", 5);
        window.unknown("b", 5);
        window.unknown("a", 2);
        (carried, window)
    }

    #[test]
    fn same_activation_accepts_anything_between_the_floor_and_the_unknown_ceiling() {
        let (carried, window) = tallies();
        let bounds = bounds("a", Some(snapshot(9, 0, 10)), 9, &carried, &window);
        assert_eq!(
            bounds,
            Bounds {
                same: true,
                low: 19,
                high: 21
            }
        );
        assert_eq!(verdict(bounds, snapshot(9, 0, 19)), Verdict::Settled);
        assert_eq!(verdict(bounds, snapshot(9, 0, 21)), Verdict::Settled);
        assert_eq!(verdict(bounds, snapshot(9, 0, 22)), Verdict::Duplicate);
        assert_eq!(verdict(bounds, snapshot(9, 0, 18)), Verdict::Waiting);
        assert_eq!(verdict(bounds, snapshot(9, 3, 19)), Verdict::Waiting);
    }

    #[test]
    fn a_room_whose_only_score_is_unknown_may_settle_with_or_without_it() {
        let (carried, window) = tallies();
        let bounds = bounds("b", Some(snapshot(3, 0, 7)), 3, &carried, &window);
        assert_eq!(
            bounds,
            Bounds {
                same: true,
                low: 7,
                high: 12
            }
        );
        assert_eq!(verdict(bounds, snapshot(3, 0, 7)), Verdict::Settled);
        assert_eq!(verdict(bounds, snapshot(3, 0, 12)), Verdict::Settled);
        assert_eq!(verdict(bounds, snapshot(3, 0, 13)), Verdict::Duplicate);
    }

    #[test]
    fn a_new_activation_holds_exactly_the_scores_it_accepted() {
        let (carried, window) = tallies();
        for previous in [Some(snapshot(9, 0, 10)), None] {
            let bounds = bounds("a", previous, 10, &carried, &window);
            assert_eq!(
                bounds,
                Bounds {
                    same: false,
                    low: 5,
                    high: 5
                }
            );
            assert_eq!(verdict(bounds, snapshot(10, 0, 5)), Verdict::Settled);
            assert_eq!(verdict(bounds, snapshot(10, 0, 7)), Verdict::Duplicate);
            assert_eq!(verdict(bounds, snapshot(10, 0, 4)), Verdict::Waiting);
        }
        let moved = bounds("b", Some(snapshot(3, 0, 7)), 4, &carried, &window);
        assert_eq!(verdict(moved, snapshot(4, 0, 0)), Verdict::Settled);
        assert_eq!(verdict(moved, snapshot(4, 0, 5)), Verdict::Duplicate);
    }

    #[test]
    fn without_unknown_scores_the_floor_is_the_only_settled_value() {
        let mut window = Tally::default();
        window.accept("a", 2);
        let bounds = bounds("a", Some(snapshot(1, 0, 6)), 1, &Tally::default(), &window);
        assert_eq!(bounds.low, bounds.high);
        assert_eq!(verdict(bounds, snapshot(1, 0, 8)), Verdict::Settled);
        assert_eq!(verdict(bounds, snapshot(1, 0, 9)), Verdict::Duplicate);
        assert_eq!(window.unknown_calls(), 0);
    }
}
