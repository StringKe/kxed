use super::{TaskSettingRule, TaskSettings, TaskSettingsError};
use std::time::Duration;

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

impl TaskSettings {
    pub fn validate(&self) -> Result<(), TaskSettingsError> {
        for (field, value) in [
            ("ready_items", self.ready_items),
            ("ready_bytes", self.ready_bytes),
            ("scheduled_items", self.scheduled_items),
            ("scheduled_bytes", self.scheduled_bytes),
            ("concurrency", self.concurrency),
            ("result_items", self.result_items),
            ("result_bytes", self.result_bytes),
            ("idempotency_items", self.idempotency_items),
            ("idempotency_key_bytes", self.idempotency_key_bytes),
            ("cron_schedules", self.cron_schedules),
            ("cron_occurrences", self.cron_occurrences),
            ("map_child_items", self.map_child_items),
            ("map_child_payload_bytes", self.map_child_payload_bytes),
            ("map_child_result_items", self.map_child_result_items),
            ("map_child_result_bytes", self.map_child_result_bytes),
            ("map_per_root_children", self.map_per_root_children),
            ("map_per_root_in_flight", self.map_per_root_in_flight),
            ("map_per_root_bytes", self.map_per_root_bytes),
            ("map_total_bytes", self.map_total_bytes),
            ("map_reorder_window", self.map_reorder_window),
        ] {
            if value == 0
                || value > tokio::sync::Semaphore::MAX_PERMITS
                || value > u32::MAX as usize
            {
                return Err(TaskSettingsError::bound(field, PERMIT_RANGE));
            }
        }
        if self.remote_concurrency.is_some_and(|value| {
            value == 0 || value > tokio::sync::Semaphore::MAX_PERMITS || value > u32::MAX as usize
        }) {
            return Err(TaskSettingsError::bound("remote_concurrency", PERMIT_RANGE));
        }
        for (field, value) in [
            ("cron_schedules", self.cron_schedules),
            ("cron_occurrences", self.cron_occurrences),
        ] {
            if value > 1_024 {
                return Err(TaskSettingsError::bound(field, "must not exceed 1024"));
            }
        }
        for (field, value) in [
            ("cron_scan_limit", self.cron_scan_limit),
            ("cron_catch_up_limit", self.cron_catch_up_limit),
            ("cron_transfer_limit", self.cron_transfer_limit),
        ] {
            if !(1..=32).contains(&value) {
                return Err(TaskSettingsError::bound(field, "must be in 1..=32"));
            }
        }
        self.validate_durations()?;
        self.validate_relationships()?;
        self.validate_queues()
    }

    fn validate_durations(&self) -> Result<(), TaskSettingsError> {
        let now = std::time::Instant::now();
        for (field, value) in [
            ("scheduled_horizon", self.scheduled_horizon),
            ("result_ttl", self.result_ttl),
            ("admission_timeout", self.admission_timeout),
            ("control_timeout", self.control_timeout()),
            ("cron_resume_fence", self.cron_resume_fence),
            ("cron_misfire_grace", self.cron_misfire_grace),
            ("remote_execute_timeout", self.remote_execute_timeout),
            ("storage_lease_duration", self.storage_lease_duration),
            ("storage_poll_interval", self.storage_poll_interval()),
            ("storage_startup_timeout", self.storage_startup_timeout),
        ] {
            if value.is_zero() || now.checked_add(value).is_none() {
                return Err(TaskSettingsError::bound(field, DEADLINE_RANGE));
            }
        }
        if std::time::SystemTime::now()
            .checked_add(self.scheduled_horizon)
            .is_none()
        {
            return Err(TaskSettingsError::bound(
                "scheduled_horizon",
                DEADLINE_RANGE,
            ));
        }
        for (field, value, limit, text) in [
            (
                "storage_startup_timeout",
                self.storage_startup_timeout,
                Duration::from_secs(300),
                "must not exceed 300s",
            ),
            ("result_ttl", self.result_ttl, DAY, "must not exceed 24h"),
            (
                "remote_execute_timeout",
                self.remote_execute_timeout,
                DAY,
                "must not exceed 24h",
            ),
            (
                "storage_lease_duration",
                self.storage_lease_duration,
                DAY,
                "must not exceed 24h",
            ),
        ] {
            if value > limit {
                return Err(TaskSettingsError::bound(field, text));
            }
        }
        if !self.slow_threshold.is_zero()
            && !(Duration::from_millis(1)..=DAY).contains(&self.slow_threshold)
        {
            return Err(TaskSettingsError::bound(
                "slow_threshold",
                "must be 0s or in 1ms..=24h",
            ));
        }
        if !(Duration::from_secs(60)..=DAY * 365).contains(&self.dead_letter_retention) {
            return Err(TaskSettingsError::bound(
                "dead_letter_retention",
                "must be in 1m..=365d",
            ));
        }
        if self.cron_resume_fence < Duration::from_secs(1) {
            return Err(TaskSettingsError::bound(
                "cron_resume_fence",
                "must be at least 1s",
            ));
        }
        if self.storage_lease_duration.as_millis() == 0 {
            return Err(TaskSettingsError::bound(
                "storage_lease_duration",
                "must be at least 1ms",
            ));
        }
        // 未显式设置时按租期推导，不会越界；只有显式值会在这里以原键名报错。
        if self.storage_poll_interval() > self.storage_lease_duration / 3 {
            return Err(TaskSettingsError::related(
                "storage_poll_interval",
                TaskSettingRule::NotAboveThirdOf("storage_lease_duration"),
            ));
        }
        Ok(())
    }

    fn validate_relationships(&self) -> Result<(), TaskSettingsError> {
        use TaskSettingRule::{NotAbove, NotBelow};
        for (holds, field, rule) in [
            (
                self.map_per_root_children <= self.map_child_items,
                "map_per_root_children",
                NotAbove("map_child_items"),
            ),
            (
                self.map_per_root_in_flight <= self.map_per_root_children,
                "map_per_root_in_flight",
                NotAbove("map_per_root_children"),
            ),
            (
                self.map_per_root_in_flight <= self.concurrency,
                "map_per_root_in_flight",
                NotAbove("concurrency"),
            ),
            (
                self.map_reorder_window >= self.map_per_root_in_flight,
                "map_reorder_window",
                NotBelow("map_per_root_in_flight"),
            ),
            (
                self.map_reorder_window <= self.map_per_root_children,
                "map_reorder_window",
                NotAbove("map_per_root_children"),
            ),
            (
                self.map_per_root_bytes <= self.map_total_bytes,
                "map_per_root_bytes",
                NotAbove("map_total_bytes"),
            ),
            (
                self.map_child_payload_bytes <= self.map_total_bytes,
                "map_child_payload_bytes",
                NotAbove("map_total_bytes"),
            ),
            (
                self.map_child_result_bytes <= self.map_total_bytes,
                "map_child_result_bytes",
                NotAbove("map_total_bytes"),
            ),
        ] {
            if !holds {
                return Err(TaskSettingsError::related(field, rule));
            }
        }
        Ok(())
    }

    /// 持久存储额外要求：单次控制操作必须在 lease 的三分之一内结束，否则续租来不及就会被别的进程领走。
    /// 带持久存储启动的宿主应在读取配置时一并调用，把错误留在配置阶段。
    pub fn validate_durable(&self) -> Result<(), TaskSettingsError> {
        self.validate()?;
        if self.control_timeout() > self.storage_lease_duration / 3 {
            return Err(TaskSettingsError::related(
                "control_timeout",
                TaskSettingRule::NotAboveThirdOf("storage_lease_duration"),
            ));
        }
        Ok(())
    }
}

const PERMIT_RANGE: &str = "must be in 1..=u32::MAX";
const DEADLINE_RANGE: &str = "must be non-zero and representable as a deadline";
