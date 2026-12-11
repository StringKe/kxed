//! `ResidentSettings`：容量预算、调用超时与放置租约的运行期参数及边界校验。

use std::time::Duration;

mod error;
mod release;
mod skip;

pub use error::{ResidentSettingBound, ResidentSettingRule, ResidentSettingsError};

/// `residents.capacity.instances` 的编译期上限。
pub const MAX_RESIDENT_INSTANCES: usize = 262_144;
/// `residents.capacity.mailbox` 的编译期上限。
pub const MAX_RESIDENT_MAILBOX: usize = 4_096;
/// `residents.capacity.mailbox_bytes` 的编译期上限（1 GiB）。
pub const MAX_RESIDENT_MAILBOX_BYTES: usize = 1_024 * 1_024 * 1_024;
/// `residents.capacity.id_bytes` 的编译期上限（256 MiB）。
pub const MAX_RESIDENT_ID_BUDGET: usize = 256 * 1_024 * 1_024;
/// `residents.call_timeout` 与 `residents.activate_timeout` 的编译期上限。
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

/// [`crate::resident::ResidentRef`] 对瞬态 `Unavailable` 与 `Busy` 的自动退避重试参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResidentCallRetry {
    /// 包含首次尝试在内的最大总尝试次数；`1` 表示不重试。
    pub max_attempts: u32,
    /// 首次重试前的退避基数，后续尝试按指数倍增并附加半程确定性抖动。
    pub initial_backoff: Duration,
    /// 单次退避等待的时长上限，不得小于 `initial_backoff`。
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

/// Resident 运行期的容量、超时、放置租约与重试设置。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResidentSettings {
    /// 为 `false` 时本进程不向集群通告 `resident_hosting`，仅作为客户端发起调用而不托管实体。
    pub hosting_enabled: bool,
    /// 本进程同时处于激活态的实体实例数上限。
    pub capacity_instances: usize,
    /// 单个实体邮箱的排队消息条数上限。
    pub capacity_mailbox: usize,
    /// 全进程排队与执行中消息占用的编码字节总预算；耗尽时新投递立即返回 `Busy`。
    pub capacity_mailbox_bytes: usize,
    /// 本进程激活实体标识占用的总字节预算上限。
    pub capacity_id_bytes: usize,
    /// [`crate::resident::ResidentRef::call`] 的默认调用超时。
    pub call_timeout: Duration,
    /// [`crate::resident::Resident::activate`] 的执行超时。
    pub activate_timeout: Duration,
    /// [`crate::resident::Resident::deactivate`] 的执行超时，超时后取消该回调。
    pub deactivate_timeout: Duration,
    /// `#[resident]` 未显式指定 `idle` 时采用的默认空闲停用时长；`Duration::ZERO` 表示常驻。
    pub idle_timeout: Duration,
    /// 放置视图重算与租约续期周期。
    pub placement_lease_renew_interval: Duration,
    /// 本地放置租约有效期，须满足 `>= 4 * placement_lease_renew_interval`。
    pub placement_lease_duration: Duration,
    /// 接管静默窗口在租约有效期之上附加的宽限时长。
    pub placement_claim_grace: Duration,
    /// 前任节点处理释放询问的等待时限，须小于 `call_timeout` 与单轮接管跨度。
    pub placement_release_timeout: Duration,
    /// 单次远端调用允许跟随归属重定向的最大跳数。
    pub placement_max_redirects: usize,
    /// 单个实体接管握手同时并发探测的前任节点数上限。
    pub placement_claim_concurrency: usize,
    /// 客户端对 `Unavailable` 与 `Busy` 的自动重试配置。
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
            call_timeout: Duration::from_millis(7_500),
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
    /// 校验全部字段上下界及跨字段时序不变量；存在越界或约束冲突时直接返回错误。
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
        bounded_usize(
            "capacity_mailbox_bytes",
            self.capacity_mailbox_bytes,
            crate::resident::wire::MAX_PAYLOAD,
            MAX_RESIDENT_MAILBOX_BYTES,
        )?;
        bounded_usize(
            "capacity_id_bytes",
            self.capacity_id_bytes,
            crate::resident::id::MAX_RESIDENT_ID_BYTES,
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
