//! `ResidentSettings`：容量、超时与放置租约的运行期配置。只做类型与
//! `validate()`；facade 的 `ConfigSection`（namespace、source precedence、
//! 错误脱敏）在更上层的 crate 里实现，不属于本 crate。

use std::time::Duration;

mod error;
mod release;
mod skip;

pub use error::{ResidentSettingBound, ResidentSettingRule, ResidentSettingsError};

/// `residents.capacity.instances` 的编译期上限。
pub const MAX_RESIDENT_INSTANCES: usize = 262_144;
/// `residents.capacity.mailbox` 的编译期上限。
pub const MAX_RESIDENT_MAILBOX: usize = 4_096;
/// `residents.capacity.mailbox_bytes` 的编译期上限（1GiB）。
pub const MAX_RESIDENT_MAILBOX_BYTES: usize = 1_024 * 1_024 * 1_024;
/// `residents.capacity.id_bytes` 的编译期上限（256MiB）。
pub const MAX_RESIDENT_ID_BUDGET: usize = 256 * 1_024 * 1_024;
/// `residents.call_timeout` / `residents.activate_timeout` 的编译期上限。
pub const MAX_RESIDENT_CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// `residents.deactivate_timeout` 的编译期上限。
pub const MAX_RESIDENT_DEACTIVATE_TIMEOUT: Duration = Duration::from_secs(30);
/// `residents.idle_timeout` 的编译期上限；`Duration::ZERO` 表示常驻。
pub const MAX_RESIDENT_IDLE_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
/// `residents.placement.lease_renew_interval` 的编译期上限。
pub const MAX_RESIDENT_LEASE_RENEW_INTERVAL: Duration = Duration::from_secs(5);
/// `residents.placement.lease_duration` 的编译期上限。
pub const MAX_RESIDENT_LEASE_DURATION: Duration = Duration::from_secs(60);
/// `residents.placement.claim_grace` 的编译期上限。
pub const MAX_RESIDENT_CLAIM_GRACE: Duration = Duration::from_secs(30);
/// `residents.placement.release_timeout` 的编译期上限。
pub const MAX_RESIDENT_RELEASE_TIMEOUT: Duration = Duration::from_secs(60);
/// `residents.placement.max_redirects` 的编译期上限。
pub const MAX_RESIDENT_REDIRECTS: usize = 8;
/// `residents.placement.claim_concurrency` 的编译期上限。
pub const MAX_RESIDENT_CLAIM_CONCURRENCY: usize = 64;
/// `residents.call_retry.max_attempts` 的编译期上限。
pub const MAX_RESIDENT_CALL_ATTEMPTS: u32 = 16;
/// `residents.call_retry.initial_backoff` 的编译期上限。
pub const MAX_RESIDENT_CALL_INITIAL_BACKOFF: Duration = Duration::from_secs(5);
/// `residents.call_retry.max_backoff` 的编译期上限。
pub const MAX_RESIDENT_CALL_MAX_BACKOFF: Duration = Duration::from_secs(30);

const MIN_LEASE_RENEW_INTERVAL: Duration = Duration::from_millis(50);
const MIN_TIMEOUT: Duration = Duration::from_millis(1);

/// 框架在 `Unavailable` 上的自动重试预算。放置面在成员变化后需要一个收敛
/// 窗口，第一次冷激活必然撞上它；重试耗尽才向调用方抛 `Unavailable`。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentCallRetry {
    /// 含首次尝试在内的总次数；`1` 表示不重试。
    pub max_attempts: u32,
    /// 第一次重试前的退避基数，之后指数增长并加确定性抖动。
    pub initial_backoff: Duration,
    /// 退避上限；必须不小于 `initial_backoff`。
    pub max_backoff: Duration,
}

impl Default for ResidentCallRetry {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            initial_backoff: Duration::from_millis(50),
            max_backoff: Duration::from_millis(400),
        }
    }
}

/// 容量、超时与放置租约设置；字段与上下界见 `docs/RESIDENT.md` 的配置表。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidentSettings {
    /// 关闭时本进程不发布 `resident_hosting`，不进入放置候选集，只能作为调用方。
    pub hosting_enabled: bool,
    /// 本进程同时激活的实体数上限。
    pub capacity_instances: usize,
    /// 单实体 mailbox 深度上限。
    pub capacity_mailbox: usize,
    /// 全进程 mailbox 里排队与处理中的调用编码字节预算；耗尽时新投递立即 `Busy`。
    pub capacity_mailbox_bytes: usize,
    /// 排队中 `ResidentId` 占用的字节预算上限。
    pub capacity_id_bytes: usize,
    /// `ResidentRef::call` 的默认调用截止时间。
    pub call_timeout: Duration,
    /// `Resident::activate` 的截止时间。
    pub activate_timeout: Duration,
    /// `Resident::deactivate` 的截止时间，超时 abort。
    pub deactivate_timeout: Duration,
    /// `#[resident]` 省略 `idle` 时使用的空闲超时；`ZERO` 表示常驻。声明里写了
    /// `idle` 的实体不受它影响。
    pub idle_timeout: Duration,
    /// 放置视图重算周期。
    pub placement_lease_renew_interval: Duration,
    /// 放置租约有效期；必须 `>= 4 * placement_lease_renew_interval`。
    pub placement_lease_duration: Duration,
    /// 新 owner 等待前任释放确认的宽限期。
    pub placement_claim_grace: Duration,
    /// 释放确认 ask 的截止时间；必须小于 `call_timeout` 与接管跨度。
    pub placement_release_timeout: Duration,
    /// 单次调用允许被重定向的最大次数。
    pub placement_max_redirects: usize,
    /// 一次接管握手同时探测的前任数上限。再平衡会让大量 key 同时冷激活，每个
    /// key 又向全部前任扇出，无上限并发会直接打爆对端的 peer credit。
    pub placement_claim_concurrency: usize,
    /// `ResidentRef` 在 `Unavailable` / `Busy` 上的自动重试预算。
    pub call_retry: ResidentCallRetry,
}

impl Default for ResidentSettings {
    fn default() -> Self {
        Self {
            hosting_enabled: true,
            capacity_instances: 16_384,
            capacity_mailbox: 64,
            capacity_mailbox_bytes: 64 * 1_024 * 1_024,
            capacity_id_bytes: 8 * 1_024 * 1_024,
            call_timeout: Duration::from_secs(5),
            activate_timeout: Duration::from_secs(5),
            deactivate_timeout: Duration::from_secs(2),
            idle_timeout: Duration::from_secs(5 * 60),
            placement_lease_renew_interval: Duration::from_millis(500),
            placement_lease_duration: Duration::from_secs(3),
            placement_claim_grace: Duration::from_secs(1),
            placement_release_timeout: Duration::from_secs(1),
            placement_max_redirects: 3,
            placement_claim_concurrency: 4,
            call_retry: ResidentCallRetry::default(),
        }
    }
}

impl ResidentSettings {
    /// fail-closed 校验：越界或跨字段矛盾一律拒绝，不做静默夹紧。
    pub fn validate(&self) -> Result<(), ResidentSettingsError> {
        self.validate_capacity()?;
        self.validate_timeouts()?;
        self.validate_placement()?;
        self.validate_release_window()?;
        self.validate_handshake_skip()?;
        self.validate_call_retry()?;
        Ok(())
    }

    fn validate_capacity(&self) -> Result<(), ResidentSettingsError> {
        bounded_usize(
            "capacity_instances",
            self.capacity_instances,
            1,
            MAX_RESIDENT_INSTANCES,
        )?;
        bounded_usize(
            "capacity_mailbox",
            self.capacity_mailbox,
            1,
            MAX_RESIDENT_MAILBOX,
        )?;
        // 预算装不下一条最大的合法调用时，该调用永远 `Busy`，调用方却会一直按可重试处理。
        bounded_usize(
            "capacity_mailbox_bytes",
            self.capacity_mailbox_bytes,
            crate::wire::MAX_PAYLOAD,
            MAX_RESIDENT_MAILBOX_BYTES,
        )?;
        // 预算装不下一个最长的合法 id 时，该 id 的冷激活永远 `Busy`，调用方却会一直按可重试处理。
        bounded_usize(
            "capacity_id_bytes",
            self.capacity_id_bytes,
            crate::id::MAX_RESIDENT_ID_BYTES,
            MAX_RESIDENT_ID_BUDGET,
        )?;
        Ok(())
    }

    fn validate_timeouts(&self) -> Result<(), ResidentSettingsError> {
        bounded_duration(
            "call_timeout",
            self.call_timeout,
            MIN_TIMEOUT,
            MAX_RESIDENT_CALL_TIMEOUT,
        )?;
        bounded_duration(
            "activate_timeout",
            self.activate_timeout,
            MIN_TIMEOUT,
            MAX_RESIDENT_CALL_TIMEOUT,
        )?;
        bounded_duration(
            "deactivate_timeout",
            self.deactivate_timeout,
            MIN_TIMEOUT,
            MAX_RESIDENT_DEACTIVATE_TIMEOUT,
        )?;
        bounded_duration(
            "idle_timeout",
            self.idle_timeout,
            Duration::ZERO,
            MAX_RESIDENT_IDLE_TIMEOUT,
        )?;
        if self.deactivate_timeout > self.call_timeout {
            return Err(ResidentSettingsError::new(
                "deactivate_timeout",
                ResidentSettingRule::NotAbove("call_timeout"),
            ));
        }
        Ok(())
    }

    fn validate_placement(&self) -> Result<(), ResidentSettingsError> {
        bounded_duration(
            "placement_lease_renew_interval",
            self.placement_lease_renew_interval,
            MIN_LEASE_RENEW_INTERVAL,
            MAX_RESIDENT_LEASE_RENEW_INTERVAL,
        )?;
        bounded_duration(
            "placement_lease_duration",
            self.placement_lease_duration,
            MIN_LEASE_RENEW_INTERVAL,
            MAX_RESIDENT_LEASE_DURATION,
        )?;
        if self.placement_lease_duration < self.placement_lease_renew_interval.saturating_mul(4) {
            return Err(ResidentSettingsError::new(
                "placement_lease_duration",
                ResidentSettingRule::AtLeastFourTimes("placement_lease_renew_interval"),
            ));
        }
        bounded_duration(
            "placement_claim_grace",
            self.placement_claim_grace,
            Duration::ZERO,
            MAX_RESIDENT_CLAIM_GRACE,
        )?;
        bounded_duration(
            "placement_release_timeout",
            self.placement_release_timeout,
            MIN_TIMEOUT,
            MAX_RESIDENT_RELEASE_TIMEOUT,
        )?;
        if self.placement_release_timeout >= self.call_timeout {
            return Err(ResidentSettingsError::new(
                "placement_release_timeout",
                ResidentSettingRule::Below("call_timeout"),
            ));
        }
        bounded_usize(
            "placement_max_redirects",
            self.placement_max_redirects,
            0,
            MAX_RESIDENT_REDIRECTS,
        )?;
        bounded_usize(
            "placement_claim_concurrency",
            self.placement_claim_concurrency,
            1,
            MAX_RESIDENT_CLAIM_CONCURRENCY,
        )?;
        Ok(())
    }

    fn validate_call_retry(&self) -> Result<(), ResidentSettingsError> {
        let retry = self.call_retry;
        bounded(
            "call_retry_max_attempts",
            retry.max_attempts.into(),
            1,
            MAX_RESIDENT_CALL_ATTEMPTS.into(),
        )?;
        bounded_duration(
            "call_retry_initial_backoff",
            retry.initial_backoff,
            MIN_TIMEOUT,
            MAX_RESIDENT_CALL_INITIAL_BACKOFF,
        )?;
        bounded_duration(
            "call_retry_max_backoff",
            retry.max_backoff,
            MIN_TIMEOUT,
            MAX_RESIDENT_CALL_MAX_BACKOFF,
        )?;
        // 上限小于基数会让退避在第一次重试就被夹到一个更小的值，等于配置写反
        // 了；夹紧是静默接受错误配置，这里按 fail-closed 拒绝。
        if retry.max_backoff < retry.initial_backoff {
            return Err(ResidentSettingsError::new(
                "call_retry_max_backoff",
                ResidentSettingRule::NotBelow("call_retry_initial_backoff"),
            ));
        }
        Ok(())
    }
}

fn bounded(
    field: &'static str,
    value: u64,
    min: u64,
    max: u64,
) -> Result<(), ResidentSettingsError> {
    if value < min || value > max {
        return Err(ResidentSettingsError::new(
            field,
            ResidentSettingRule::Range {
                min: ResidentSettingBound::Count(min),
                max: ResidentSettingBound::Count(max),
            },
        ));
    }
    Ok(())
}

fn bounded_usize(
    field: &'static str,
    value: usize,
    min: usize,
    max: usize,
) -> Result<(), ResidentSettingsError> {
    bounded(field, value as u64, min as u64, max as u64)
}

fn bounded_duration(
    field: &'static str,
    value: Duration,
    min: Duration,
    max: Duration,
) -> Result<(), ResidentSettingsError> {
    if value < min || value > max {
        return Err(ResidentSettingsError::new(
            field,
            ResidentSettingRule::Range {
                min: ResidentSettingBound::Duration(min),
                max: ResidentSettingBound::Duration(max),
            },
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
