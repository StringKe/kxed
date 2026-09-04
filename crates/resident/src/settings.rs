//! `ResidentSettings`：容量、超时与放置租约的运行期配置。只做类型与
//! `validate()`；facade 的 `ConfigSection`（namespace、source precedence、
//! 错误脱敏）在更上层的 crate 里实现，不属于本 crate。

use std::fmt::{Display, Formatter};
use std::time::Duration;

/// `residents.capacity.instances` 的编译期上限。
pub const MAX_RESIDENT_INSTANCES: usize = 262_144;
/// `residents.capacity.mailbox` 的编译期上限。
pub const MAX_RESIDENT_MAILBOX: usize = 4_096;
/// `residents.capacity.id_bytes` 的编译期上限（256MiB）。
pub const MAX_RESIDENT_ID_BUDGET: usize = 256 * 1_024 * 1_024;
/// `residents.call_timeout` / `residents.activate_timeout` 的编译期上限。
pub const MAX_RESIDENT_CALL_TIMEOUT: Duration = Duration::from_secs(60);
/// `residents.deactivate_timeout` 的编译期上限。
pub const MAX_RESIDENT_DEACTIVATE_TIMEOUT: Duration = Duration::from_secs(30);
/// `residents.idle_timeout` 的编译期上限；`Duration::ZERO` 表示常驻。
pub const MAX_RESIDENT_IDLE_TIMEOUT: Duration = Duration::from_secs(24 * 60 * 60);
/// `residents.placement.lease_tick` 的编译期上限。
pub const MAX_RESIDENT_LEASE_TICK: Duration = Duration::from_secs(5);
/// `residents.placement.lease_ttl` 的编译期上限。
pub const MAX_RESIDENT_LEASE_TTL: Duration = Duration::from_secs(60);
/// `residents.placement.claim_grace` 的编译期上限。
pub const MAX_RESIDENT_CLAIM_GRACE: Duration = Duration::from_secs(30);
/// `residents.placement.release_timeout` 的编译期上限。
pub const MAX_RESIDENT_RELEASE_TIMEOUT: Duration = Duration::from_secs(60);
/// `residents.placement.max_redirects` 的编译期上限。
pub const MAX_RESIDENT_REDIRECTS: usize = 8;

const MIN_LEASE_TICK: Duration = Duration::from_millis(50);
const MIN_TIMEOUT: Duration = Duration::from_millis(1);

/// 容量、超时与放置租约设置；字段与上下界见 `docs/RESIDENT.md` 的配置表。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidentSettings {
    /// 关闭时本进程不发布 `resident_hosting`，不进入放置候选集，只能作为调用方。
    pub hosting_enabled: bool,
    /// 本进程同时激活的实体数上限。
    pub capacity_instances: usize,
    /// 单实体 mailbox 深度上限。
    pub capacity_mailbox: usize,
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
    pub placement_lease_tick: Duration,
    /// 放置租约有效期；必须 `>= 4 * placement_lease_tick`。
    pub placement_lease_ttl: Duration,
    /// 新 owner 等待前任释放确认的宽限期。
    pub placement_claim_grace: Duration,
    /// 释放确认 ask 的截止时间；必须 `< call_timeout`。
    pub placement_release_timeout: Duration,
    /// 单次调用允许被重定向的最大次数。
    pub placement_max_redirects: usize,
}

impl Default for ResidentSettings {
    fn default() -> Self {
        Self {
            hosting_enabled: true,
            capacity_instances: 16_384,
            capacity_mailbox: 64,
            capacity_id_bytes: 8 * 1_024 * 1_024,
            call_timeout: Duration::from_secs(5),
            activate_timeout: Duration::from_secs(5),
            deactivate_timeout: Duration::from_secs(2),
            idle_timeout: Duration::from_secs(5 * 60),
            placement_lease_tick: Duration::from_millis(500),
            placement_lease_ttl: Duration::from_secs(3),
            placement_claim_grace: Duration::from_secs(1),
            placement_release_timeout: Duration::from_secs(1),
            placement_max_redirects: 3,
        }
    }
}

impl ResidentSettings {
    /// fail-closed 校验：越界或跨字段矛盾一律拒绝，不做静默夹紧。
    pub fn validate(&self) -> Result<(), ResidentSettingsError> {
        self.validate_capacity()?;
        self.validate_timeouts()?;
        self.validate_placement()?;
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
        bounded_usize(
            "capacity_id_bytes",
            self.capacity_id_bytes,
            1,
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
            return Err(ResidentSettingsError {
                field: "deactivate_timeout",
            });
        }
        Ok(())
    }

    fn validate_placement(&self) -> Result<(), ResidentSettingsError> {
        bounded_duration(
            "placement_lease_tick",
            self.placement_lease_tick,
            MIN_LEASE_TICK,
            MAX_RESIDENT_LEASE_TICK,
        )?;
        bounded_duration(
            "placement_lease_ttl",
            self.placement_lease_ttl,
            MIN_LEASE_TICK,
            MAX_RESIDENT_LEASE_TTL,
        )?;
        if self.placement_lease_ttl < self.placement_lease_tick.saturating_mul(4) {
            return Err(ResidentSettingsError {
                field: "placement_lease_ttl",
            });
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
            return Err(ResidentSettingsError {
                field: "placement_release_timeout",
            });
        }
        bounded_usize(
            "placement_max_redirects",
            self.placement_max_redirects,
            0,
            MAX_RESIDENT_REDIRECTS,
        )?;
        Ok(())
    }
}

fn bounded_usize(
    field: &'static str,
    value: usize,
    min: usize,
    max: usize,
) -> Result<(), ResidentSettingsError> {
    if value < min || value > max {
        return Err(ResidentSettingsError { field });
    }
    Ok(())
}

fn bounded_duration(
    field: &'static str,
    value: Duration,
    min: Duration,
    max: Duration,
) -> Result<(), ResidentSettingsError> {
    if value < min || value > max {
        return Err(ResidentSettingsError { field });
    }
    Ok(())
}

/// [`ResidentSettings::validate`] 的失败原因；消息只含字段名，不回显配置值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentSettingsError {
    pub field: &'static str,
}

impl Display for ResidentSettingsError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "invalid Resident setting: {}", self.field)
    }
}

impl std::error::Error for ResidentSettingsError {}

#[cfg(test)]
mod tests;
