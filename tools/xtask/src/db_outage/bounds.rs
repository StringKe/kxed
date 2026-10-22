//! 每个时间上限都从被测进程的实际配置推出。取值来源：
//! `examples/full-backend/config/environments/external/{database,redis}.toml`、各 plugin 的默认
//! `health_check_failure_threshold`、`tasks.storage.connect_timeout` 默认值，以及 `overrides` 显式覆盖的键。

use super::docker::Kind;
use std::time::Duration;

/// 覆盖 `server.http.handler_timeout` 的默认 30s：hang 场景的请求要等满它，缩短只为控制总时长。
pub const HANDLER_TIMEOUT: Duration = Duration::from_secs(10);
/// 覆盖两个 plugin 的 `health_check_interval`（external 为 30s），readiness 翻转才能在秒级观察到。
const HEALTH_INTERVAL: Duration = Duration::from_secs(1);
const HEALTH_THRESHOLD: u32 = 3;
const DATABASE_HEALTH_TIMEOUT: Duration = Duration::from_millis(2_000);
const DATABASE_ACQUIRE_TIMEOUT: Duration = Duration::from_millis(5_000);
const REDIS_HEALTH_TIMEOUT: Duration = Duration::from_millis(2_000);
const REDIS_CONNECT_TIMEOUT: Duration = Duration::from_millis(5_000);
/// 覆盖 `redis.reconnect_max_backoff`（external 为 30s）：恢复要等 Fred 的下一次退避重连，封顶压低后恢复耗时不再随故障时长跳到下一档。
const REDIS_RECONNECT_MAX_BACKOFF: Duration = Duration::from_millis(2_000);
const TASK_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const LEASE: Duration = Duration::from_secs(6);
pub const SLEEPS_MS: [u64; 6] = [500, 2_000, 4_000, 6_000, 8_000, 10_000];
const SLACK: Duration = Duration::from_secs(5);

pub fn overrides() -> Vec<(String, String)> {
    [
        (
            "KXED__SERVER__HTTP__HANDLER_TIMEOUT",
            format!("{}s", HANDLER_TIMEOUT.as_secs()),
        ),
        (
            "KXED__DATABASE__HEALTH_CHECK_INTERVAL",
            format!("{}s", HEALTH_INTERVAL.as_secs()),
        ),
        (
            "KXED__REDIS__HEALTH_CHECK_INTERVAL",
            format!("{}s", HEALTH_INTERVAL.as_secs()),
        ),
        (
            "KXED__REDIS__RECONNECT_MAX_BACKOFF",
            format!("{}ms", REDIS_RECONNECT_MAX_BACKOFF.as_millis()),
        ),
        (
            "KXED__TASKS__STORAGE__LEASE_DURATION",
            format!("{}s", LEASE.as_secs()),
        ),
        ("KXED__TASKS__STORAGE__POLL_INTERVAL", "100ms".to_owned()),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_owned(), value))
    .collect()
}

/// handler 超过 handler timeout 即被取消并返回 504；其余失败路径（acquire、command、admission）都更短。
pub fn request() -> Duration {
    HANDLER_TIMEOUT + Duration::from_secs(2)
}

/// 读超时大于判定上限，挂住的请求会以超限耗时被判 FAIL，而不是被客户端自己截断。
pub fn client_timeout() -> Duration {
    request() * 2
}

/// 连续 `threshold` 次探测失败才降级；故障前刚开始的一轮可能仍成功，所以多算一轮。
/// SeaORM 一轮最坏是业务池 ping 超时加独立探测池复查超时。
pub fn readiness(kind: Kind) -> Duration {
    let round = if kind.is_sql() {
        HEALTH_INTERVAL + DATABASE_HEALTH_TIMEOUT * 2
    } else {
        HEALTH_INTERVAL + REDIS_HEALTH_TIMEOUT
    };
    round * (HEALTH_THRESHOLD + 1) + SLACK
}

/// 从数据源重新接受连接算起：SQL 新建连接受 acquire 期限约束，Redis 要等 Fred 的下一次退避重连。
pub fn recovery(kind: Kind) -> Duration {
    let reconnect = if kind.is_sql() {
        DATABASE_ACQUIRE_TIMEOUT + HEALTH_INTERVAL + DATABASE_HEALTH_TIMEOUT * 2
    } else {
        REDIS_RECONNECT_MAX_BACKOFF + REDIS_CONNECT_TIMEOUT + HEALTH_INTERVAL + REDIS_HEALTH_TIMEOUT
    };
    reconnect.max(TASK_CONNECT_TIMEOUT) + SLACK
}

/// 故障中被撤销的执行要等存储里的租约到期才被重新领取，再完整跑一遍最长的 sleep。
pub fn tasks(kind: Kind) -> Duration {
    recovery(kind) + LEASE + Duration::from_millis(SLEEPS_MS[SLEEPS_MS.len() - 1]) + SLACK
}

/// `down` 与 `up` 之后全部进程跟上的上限：业务库承载时每秒读一次控制行，再加一次读取期限（连接期限）与余量。
pub fn maintenance_follow() -> Duration {
    HEALTH_INTERVAL + TASK_CONNECT_TIMEOUT + SLACK
}

const NOTIFY_POLL: Duration = Duration::from_secs(2);
const NOTIFY_LEASE: Duration = Duration::from_secs(8);

/// 覆盖 `notify.poll_interval`（缺省 500ms）与 `notify.lease_duration`（缺省 30s）：带 `.within` 的发送不叫醒 relay，
/// 行最迟 `NOTIFY_POLL` 后才被领取，故障才有机会落在投递之前；租约缩短让交还的行在恢复后很快被重新领取。
pub fn notify_overrides() -> Vec<(String, String)> {
    vec![
        (
            "KXED__NOTIFY__POLL_INTERVAL".to_owned(),
            format!("{}s", NOTIFY_POLL.as_secs()),
        ),
        (
            "KXED__NOTIFY__LEASE_DURATION".to_owned(),
            format!("{}s", NOTIFY_LEASE.as_secs()),
        ),
    ]
}

/// 恢复后交还的行要等下一轮轮询与租约到期才被重新领取并推送。
pub fn notify(kind: Kind) -> Duration {
    recovery(kind) + NOTIFY_POLL * 2 + NOTIFY_LEASE + SLACK
}

pub const NOTIFY_QUIET: Duration = Duration::from_secs(4);

/// 维护状态每 `HEALTH_INTERVAL` 读一次控制行，冻结与黑洞下一次读取最长等 `TASK_CONNECT_TIMEOUT`：
/// 故障要持续到至少两轮读取都失败，「读取失败时保持上一次的结论」才算测到。
pub fn maintenance_hold() -> Duration {
    (HEALTH_INTERVAL + TASK_CONNECT_TIMEOUT) * 2
}
