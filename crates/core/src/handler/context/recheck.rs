//! 长连接上身份复查的节奏：缺省每次检查都按认证记录复查，连接可以改成固定间隔，间隔内只查本地到期。

use crate::access::Grants;
use parking_lot::Mutex;
use std::time::{Duration, Instant};

/// 一条连接共用一份：`ws.app()` 克隆出去的上下文读到同一个间隔与同一份上次复查的时刻。
#[derive(Default)]
pub(super) struct ConnectionChecks {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    interval: Duration,
    passed: Vec<Passed>,
}

/// 一个 guard 的身份上次复查通过的时刻，与那之后读到的角色和权限。
struct Passed {
    guard: String,
    at: Instant,
    grants: Option<Grants>,
}

impl Passed {
    fn fresh(&self, guard: &str, now: Instant, interval: Duration) -> bool {
        self.guard == guard && now.saturating_duration_since(self.at) < interval
    }
}

impl ConnectionChecks {
    /// 换间隔后已有的记录作废，下一次检查照常复查。
    pub(super) fn set_interval(&self, interval: Duration) {
        let mut state = self.state.lock();
        state.interval = interval;
        state.passed.clear();
    }

    /// 这个 guard 的身份在间隔内复查通过过；间隔为零时总是 `false`，即每次都复查。
    pub(super) fn fresh(&self, guard: &str, now: Instant) -> bool {
        let state = self.state.lock();
        let interval = state.interval;
        state
            .passed
            .iter()
            .any(|passed| passed.fresh(guard, now, interval))
    }

    /// 记下一次通过，此前读到的角色与权限随之作废；间隔为零时不记。
    pub(super) fn pass(&self, guard: &str, now: Instant) {
        let mut state = self.state.lock();
        state.passed.retain(|passed| passed.guard != guard);
        if !state.interval.is_zero() {
            state.passed.push(Passed {
                guard: guard.to_owned(),
                at: now,
                grants: None,
            });
        }
    }

    /// 复查没通过：这个 guard 的记录作废。
    pub(super) fn fail(&self, guard: &str) {
        let mut state = self.state.lock();
        state.passed.retain(|passed| passed.guard != guard);
    }

    /// 间隔内上次读到的角色与权限。
    pub(super) fn grants(&self, guard: &str, now: Instant) -> Option<Grants> {
        let state = self.state.lock();
        let interval = state.interval;
        let known = state
            .passed
            .iter()
            .find(|passed| passed.fresh(guard, now, interval));
        known.and_then(|passed| passed.grants.clone())
    }

    pub(super) fn remember(&self, guard: &str, now: Instant, grants: &Grants) {
        let mut state = self.state.lock();
        let interval = state.interval;
        let known = state
            .passed
            .iter_mut()
            .find(|passed| passed.fresh(guard, now, interval));
        if let Some(passed) = known {
            passed.grants = Some(grants.clone());
        }
    }
}
