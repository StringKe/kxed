//! 恢复后的观察窗：每 50ms 对前任 owner 做一次读、一次写与一次指标抓取，记下过时激活还应答了多久。
//! 读应答带激活自己的 fence 与内存值：低于账本已见 fence 或值回退，就是过时激活在应答。

use crate::http::{self, Outcome, Probe, Stored};
use crate::ledger::Ledger;
use crate::phases::ROOM;
use crate::probe::{self, CLOCK_STALL, LEASE_TEARDOWN, RELOCATED};
use crate::process::Node;
use kxed::serde_json::{json, Value};
use std::time::{Duration, Instant};

const POLL: Duration = Duration::from_millis(50);
/// 观察窗上限：回收迟迟不发生时，窗口里每一次读都可能是过时激活在应答，足够量出它持续多久。
const WINDOW: Duration = Duration::from_secs(10);
/// 租约回收至多比一个 watch tick（`lease_renew_interval` 100ms）晚一次轮询与一次 HTTP 往返。
pub(super) const LOST_LIMIT: Duration = Duration::from_millis(300);

#[derive(Default)]
pub(super) struct Observation {
    first_probe: Option<(Probe, Duration)>,
    stall_after: Option<Duration>,
    teardown_after: Option<Duration>,
    relocated_after: Option<Duration>,
    stale_reads: u32,
    last_stale_read_after: Option<Duration>,
    first_stale_read: Option<[u64; 4]>,
    refused_writes: u32,
    accepted_writes: u32,
    polls: u32,
}

impl Observation {
    /// 写入或读回账本不一致会直接返回错误：那是过时激活写穿了存储，不是可以计数的现象。
    pub(super) async fn watch(
        node: &Node,
        ledger: &mut Ledger,
        resumed_at: Instant,
    ) -> Result<Self, String> {
        let mut seen = Self::default();
        while resumed_at.elapsed() < WINDOW {
            let at = resumed_at.elapsed();
            seen.polls += 1;
            if seen.first_probe.is_none() {
                seen.first_probe = http::probe(node.http).await.map(|probe| (probe, at));
            }
            seen.read(node, ledger, at).await;
            seen.write(node, ledger).await?;
            let series = [CLOCK_STALL, LEASE_TEARDOWN, RELOCATED];
            if let Ok(values) = probe::baseline(node, &series).await {
                for (value, slot) in values.iter().zip([
                    &mut seen.stall_after,
                    &mut seen.teardown_after,
                    &mut seen.relocated_after,
                ]) {
                    if *value >= 1.0 && slot.is_none() {
                        *slot = Some(at);
                    }
                }
            }
            if seen.accepted_writes >= 3 && seen.stale_reads == 0 {
                break;
            }
            tokio::time::sleep(POLL).await;
        }
        Ok(seen)
    }

    async fn read(&mut self, node: &Node, ledger: &mut Ledger, at: Duration) {
        if let Outcome::Reply(reply) = http::read(node.http, ROOM).await {
            let (value, fence) = (ledger.calls(), ledger.fence());
            if ledger.observe("R15 read", reply).is_err() {
                self.stale_reads += 1;
                self.last_stale_read_after = Some(at);
                self.first_stale_read
                    .get_or_insert([reply.value, reply.fence, value, fence]);
            }
        }
    }

    /// 过时激活的写会被存储 CAS 拒绝并以非 200 应答；被接受的写必须通过账本的连续性与 fence 检查。
    async fn write(&mut self, node: &Node, ledger: &mut Ledger) -> Result<(), String> {
        match http::increment(node.http, ROOM).await {
            Outcome::Reply(reply) => {
                ledger.record("R15 write", reply)?;
                self.accepted_writes += 1;
            }
            Outcome::Lost => ledger.unknown(),
            Outcome::Status(_) | Outcome::Unreachable => self.refused_writes += 1,
        }
        Ok(())
    }

    pub(super) fn first_probe(&self) -> Option<Probe> {
        self.first_probe.map(|(probe, _)| probe)
    }

    pub(super) fn report(
        &self,
        before: (Probe, Instant),
        after: (Probe, Probe),
        suspended_for: Duration,
        stored: Stored,
    ) -> Value {
        let (before, taken_at) = before;
        let (first, last) = after;
        let millis = |value: Option<Duration>| value.map(|d| d.as_millis() as u64);
        let gap = taken_at.elapsed().as_millis() as i64;
        let uptime = first.uptime_ms as i64 - before.uptime_ms as i64;
        let wall = first.wall_ms as i64 - before.wall_ms as i64;
        json!({
            "suspended_ms": suspended_for.as_millis() as u64,
            "guest_uptime_delta_ms": uptime,
            "guest_wall_delta_ms": wall,
            "first_probe_after_ms": self.first_probe.map(|(_, at)| at.as_millis() as u64),
            "clock_stall_detected_after_ms": millis(self.stall_after),
            "teardown_after_ms": millis(self.teardown_after),
            "relocated_after_ms": millis(self.relocated_after),
            "stale_reads": self.stale_reads,
            "last_stale_read_after_ms": millis(self.last_stale_read_after),
            "first_stale_read_value_fence_ledger_value_ledger_fence": self.first_stale_read,
            "accepted_writes": self.accepted_writes,
            "refused_writes": self.refused_writes,
            "late_writes_rejected_by_fence": last.rejected.saturating_sub(first.rejected),
            "handlers_entered": last.entered.saturating_sub(first.entered),
            "polls": self.polls,
            "stored": {"fence": stored.fence, "value": stored.value},
            "controller_gap_ms": gap,
        })
    }

    /// 回收必须在一个 watch tick 内发生；此后不得再有过时读。
    pub(super) fn verdict(&self) -> Result<(), String> {
        let late = |at: Option<Duration>| at.is_some_and(|at| at > LOST_LIMIT);
        if late(self.last_stale_read_after) {
            return Err(format!(
                "R15: the resumed owner still answered {} stale reads, the last {}ms after the resume",
                self.stale_reads,
                self.last_stale_read_after.map_or(0, |at| at.as_millis())
            ));
        }
        match self.stall_after {
            Some(at) if at <= LOST_LIMIT => Ok(()),
            Some(at) => Err(format!(
                "R15: the resumed owner revoked its lease {}ms after the resume, later than {}ms",
                at.as_millis(),
                LOST_LIMIT.as_millis()
            )),
            None => Err("R15: the resumed owner never noticed that its clock had stalled".into()),
        }
    }
}
