//! 每个时间上限都从被测进程的实际配置推出。取值来源：
//! `examples/full-backend/config/environments/external/{database,redis}.toml`、各 plugin 的默认
//! `health_failure_threshold`、`tasks.storage.connect_timeout` 默认值，以及 `overrides` 显式覆盖的键。

use super::docker::Kind;
use std::time::Duration;

/// 覆盖 `security.request_timeout_ms` 的默认 30000：hang 场景的请求要等满它，缩短只为控制总时长。
pub const REQUEST_TIMEOUT: Duration = Duration::from_millis(10_000);
/// 覆盖两个 plugin 的 `health_check_interval_secs`（external 为 30），readiness 翻转才能在秒级观察到。
const HEALTH_INTERVAL: Duration = Duration::from_secs(1);
const HEALTH_THRESHOLD: u32 = 3;
const DATABASE_HEALTH_TIMEOUT: Duration = Duration::from_millis(2_000);
const DATABASE_ACQUIRE_TIMEOUT: Duration = Duration::from_millis(5_000);
const REDIS_HEALTH_TIMEOUT: Duration = Duration::from_millis(2_000);
const REDIS_CONNECTION_TIMEOUT: Duration = Duration::from_millis(5_000);
/// 覆盖 `redis.reconnect_max_delay_ms`（external 为 30000）：恢复要等 Fred 的下一次退避重连，封顶压低后恢复耗时不再随故障时长跳到下一档。
const REDIS_RECONNECT_MAX_DELAY: Duration = Duration::from_millis(2_000);
const TASK_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
pub const LEASE: Duration = Duration::from_secs(6);
pub const SLEEPS_MS: [u64; 6] = [500, 2_000, 4_000, 6_000, 8_000, 10_000];
const SLACK: Duration = Duration::from_secs(5);

pub fn overrides() -> Vec<(String, String)> {
    [
        (
            "KXED__SECURITY__REQUEST_TIMEOUT_MS",
            REQUEST_TIMEOUT.as_millis().to_string(),
        ),
        (
            "KXED__DATABASE__HEALTH_CHECK_INTERVAL_SECS",
            HEALTH_INTERVAL.as_secs().to_string(),
        ),
        (
            "KXED__REDIS__HEALTH_CHECK_INTERVAL_SECS",
            HEALTH_INTERVAL.as_secs().to_string(),
        ),
        (
            "KXED__REDIS__RECONNECT_MAX_DELAY_MS",
            REDIS_RECONNECT_MAX_DELAY.as_millis().to_string(),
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

/// handler 超过 request timeout 即被取消并返回 503；其余失败路径（acquire、command、admission）都更短。
pub fn request() -> Duration {
    REQUEST_TIMEOUT + Duration::from_secs(2)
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
        REDIS_RECONNECT_MAX_DELAY
            + REDIS_CONNECTION_TIMEOUT
            + HEALTH_INTERVAL
            + REDIS_HEALTH_TIMEOUT
    };
    reconnect.max(TASK_CONNECT_TIMEOUT) + SLACK
}

/// 故障中被撤销的执行要等存储里的租约到期才被重新领取，再完整跑一遍最长的 sleep。
pub fn tasks(kind: Kind) -> Duration {
    recovery(kind) + LEASE + Duration::from_millis(SLEEPS_MS[SLEEPS_MS.len() - 1]) + SLACK
}
