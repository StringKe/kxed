use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const USER_GATE_UID: &[u8] = b"kxed-bench-presence-holder";
pub const USER_GATE_PAYLOAD: &[u8] = b"kxed-bench-user-push";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandResult {
    pub seq: u64,
    pub op: String,
    pub ok: u64,
    pub busy: u64,
    pub no_route: u64,
    pub errors: u64,
    pub p50_us: u64,
    pub p99_us: u64,
    pub max_busy_us: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeStatus {
    pub node: String,
    pub heartbeat_ms: u64,
    pub sessions: usize,
    pub live: usize,
    pub received: u64,
    pub user_received: u64,
    pub user_routes: usize,
    pub result: CommandResult,
}

impl NodeStatus {
    pub fn encode(&self) -> String {
        format!(
            "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {} {}\n",
            self.node,
            self.heartbeat_ms,
            self.sessions,
            self.live,
            self.received,
            self.user_received,
            self.user_routes,
            self.result.seq,
            self.result.op,
            self.result.ok,
            self.result.busy,
            self.result.no_route,
            self.result.errors,
            self.result.p50_us,
            self.result.p99_us,
            self.result.max_busy_us,
        )
    }

    pub fn decode(input: &str) -> Option<Self> {
        let mut fields = input.split_whitespace();
        let status = Self {
            node: fields.next()?.to_string(),
            heartbeat_ms: fields.next()?.parse().ok()?,
            sessions: fields.next()?.parse().ok()?,
            live: fields.next()?.parse().ok()?,
            received: fields.next()?.parse().ok()?,
            user_received: fields.next()?.parse().ok()?,
            user_routes: fields.next()?.parse().ok()?,
            result: CommandResult {
                seq: fields.next()?.parse().ok()?,
                op: fields.next()?.to_string(),
                ok: fields.next()?.parse().ok()?,
                busy: fields.next()?.parse().ok()?,
                no_route: fields.next()?.parse().ok()?,
                errors: fields.next()?.parse().ok()?,
                p50_us: fields.next()?.parse().ok()?,
                p99_us: fields.next()?.parse().ok()?,
                max_busy_us: fields.next()?.parse().ok()?,
            },
        };
        fields.next().is_none().then_some(status)
    }

    pub fn fresh(&self, max_age: Duration) -> bool {
        epoch_ms().saturating_sub(self.heartbeat_ms) <= max_age.as_millis() as u64
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BenchCommand {
    pub seq: u64,
    pub op: String,
    pub start_ms: u64,
    pub duration_ms: u64,
}

impl BenchCommand {
    pub fn encode(&self) -> String {
        format!(
            "{} {} {} {}\n",
            self.seq, self.op, self.start_ms, self.duration_ms
        )
    }

    pub fn decode(input: &str) -> Option<Self> {
        let mut fields = input.split_whitespace();
        let command = Self {
            seq: fields.next()?.parse().ok()?,
            op: fields.next()?.to_string(),
            start_ms: fields.next()?.parse().ok()?,
            duration_ms: fields.next()?.parse().ok()?,
        };
        fields.next().is_none().then_some(command)
    }
}

pub fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub async fn wait_until_epoch(target_ms: u64) {
    let now = epoch_ms();
    if target_ms > now {
        tokio::time::sleep(Duration::from_millis(target_ms - now)).await;
    }
}

pub fn percentile_us(samples: &mut [u64], percentile: f64) -> u64 {
    samples.sort_unstable();
    nearest_rank(samples, (percentile * 100.0).round() as usize).unwrap_or(0)
}

/// 已排序样本的 nearest-rank 百分位；空样本返回 `None`，由调用方决定报错还是省略该项。
pub fn nearest_rank(sorted: &[u64], percent: usize) -> Option<u64> {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted.get(rank.min(sorted.len()).checked_sub(1)?).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_round_trip_keeps_user_gate_and_command_identity() {
        let status = NodeStatus {
            node: "abc".into(),
            heartbeat_ms: 7,
            sessions: 9,
            live: 10,
            received: 11,
            user_received: 1,
            user_routes: 2,
            result: CommandResult {
                seq: 4,
                op: "tell-user".into(),
                ok: 12,
                busy: 13,
                no_route: 1,
                errors: 0,
                p50_us: 1,
                p99_us: 2,
                max_busy_us: 3,
            },
        };
        assert_eq!(NodeStatus::decode(&status.encode()), Some(status));
    }

    #[test]
    fn decoders_reject_trailing_fields() {
        let command = BenchCommand {
            seq: 1,
            op: "tell".into(),
            start_ms: 2,
            duration_ms: 3,
        };
        assert!(BenchCommand::decode(&(command.encode() + " extra")).is_none());
    }

    #[test]
    fn percentile_uses_nearest_rank() {
        let mut values = vec![9, 1, 5, 3];
        assert_eq!(percentile_us(&mut values, 0.50), 3);
        assert_eq!(percentile_us(&mut values, 0.99), 9);
        assert_eq!(nearest_rank(&[], 50), None);
        assert_eq!(percentile_us(&mut [], 0.50), 0);
    }
}
