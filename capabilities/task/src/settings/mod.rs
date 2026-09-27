use std::time::Duration;

mod error;
pub use error::{TaskSettingRule, TaskSettingsError};

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskSettings {
    pub ready_items: usize,
    pub ready_bytes: usize,
    pub scheduled_items: usize,
    pub scheduled_bytes: usize,
    pub scheduled_horizon: Duration,
    pub running_concurrency: usize,
    /// 入站远端执行使用独立于本机 scheduler 的并发 lane：共用一个信号量会让入站
    /// 流量饿死 graph coordinator。`None` 表示跟随 `running_concurrency`，此时
    /// 同时充当 coordinator 与 executor 的进程最坏并发是它的两倍。
    pub remote_running_concurrency: Option<usize>,
    pub result_items: usize,
    pub result_bytes: usize,
    pub result_ttl: Duration,
    pub idempotency_items: usize,
    pub idempotency_key_bytes: usize,
    pub cron_schedules: usize,
    pub cron_occurrences: usize,
    /// `take_due_owned` 单轮最多检查的 due schedule 数，上限 32。
    pub cron_scan_limit: usize,
    /// owner 侧落后超过这个 instant 数就直接跳到 `next_after(now)`，不再逐个
    /// 补跑，给隐式 catch-up replay 加上边界；上限 32。
    pub cron_catch_up_limit: usize,
    /// `Owned -> Foreign` 翻转时，单轮最多向新 owner 发送 seen window handoff
    /// 的 schedule 数；上限 32，与 `cron_scan_limit` 共用同一个安全边界。
    pub cron_transfer_limit: usize,
    /// 调度器主循环两次心跳之间超过这个时长就判定本进程停摆过（SIGSTOP、
    /// 宿主挂起、长时间 GC）：恢复后先向对端重新确认，再决定要不要触发。
    /// 下限 1 秒，太小会把普通的调度抖动当成停摆。
    pub cron_resume_fence: Duration,
    /// `false` 时本进程不参与 cron 触发（`take_due_owned` 只推进 cursor，
    /// 不产生 admission），但 `schedule_cron` 仍然正常注册，不报错。
    pub scheduling_enabled: bool,
    pub graph_child_items: usize,
    pub graph_child_payload_bytes: usize,
    pub graph_child_result_items: usize,
    pub graph_child_result_bytes: usize,
    pub graph_per_root_children: usize,
    pub graph_per_root_in_flight: usize,
    pub graph_per_root_bytes: usize,
    pub graph_total_bytes: usize,
    pub graph_reorder_window: usize,
    pub admission_deadline: Duration,
    pub control_deadline: Duration,
    pub remote_execute_deadline: Duration,
    pub storage_lease_duration: Duration,
    pub storage_poll_interval: Duration,
    /// start 时存储健康检查的预算。SQL 检查读完 namespace 的全部记录，耗时随行数增长，
    /// 不能套用单次控制操作的 `control_deadline`。
    pub storage_startup_deadline: Duration,
}

impl Default for TaskSettings {
    fn default() -> Self {
        Self {
            ready_items: 1_024,
            ready_bytes: 64 * 1_024 * 1_024,
            scheduled_items: 4_096,
            scheduled_bytes: 128 * 1_024 * 1_024,
            scheduled_horizon: Duration::from_secs(30 * 24 * 60 * 60),
            running_concurrency: 64,
            remote_running_concurrency: None,
            result_items: 4_096,
            result_bytes: 128 * 1_024 * 1_024,
            result_ttl: Duration::from_secs(5 * 60),
            idempotency_items: 4_096,
            idempotency_key_bytes: 1_024 * 1_024,
            cron_schedules: 1_024,
            cron_occurrences: 1_024,
            cron_scan_limit: 32,
            cron_catch_up_limit: 32,
            cron_transfer_limit: 32,
            cron_resume_fence: Duration::from_secs(3),
            scheduling_enabled: true,
            graph_child_items: 4_096,
            graph_child_payload_bytes: 128 * 1_024 * 1_024,
            graph_child_result_items: 4_096,
            graph_child_result_bytes: 128 * 1_024 * 1_024,
            graph_per_root_children: 1_024,
            graph_per_root_in_flight: 32,
            graph_per_root_bytes: 64 * 1_024 * 1_024,
            graph_total_bytes: 256 * 1_024 * 1_024,
            graph_reorder_window: 64,
            admission_deadline: Duration::from_secs(1),
            control_deadline: Duration::from_secs(1),
            remote_execute_deadline: Duration::from_secs(5),
            storage_lease_duration: Duration::from_secs(30),
            storage_poll_interval: Duration::from_millis(100),
            storage_startup_deadline: Duration::from_secs(10),
        }
    }
}

impl TaskSettings {
    /// 暂时性存储失败后的重试间隔。idle poll 可以配得很长，一次超时不能让领取或结算停摆整轮 poll。
    pub(crate) fn storage_retry_backoff(&self) -> Duration {
        self.storage_poll_interval.min(self.control_deadline)
    }

    pub fn validate(&self) -> Result<(), TaskSettingsError> {
        for (field, value) in [
            ("ready_items", self.ready_items),
            ("ready_bytes", self.ready_bytes),
            ("scheduled_items", self.scheduled_items),
            ("scheduled_bytes", self.scheduled_bytes),
            ("running_concurrency", self.running_concurrency),
            ("result_items", self.result_items),
            ("result_bytes", self.result_bytes),
            ("idempotency_items", self.idempotency_items),
            ("idempotency_key_bytes", self.idempotency_key_bytes),
            ("cron_schedules", self.cron_schedules),
            ("cron_occurrences", self.cron_occurrences),
            ("graph_child_items", self.graph_child_items),
            ("graph_child_payload_bytes", self.graph_child_payload_bytes),
            ("graph_child_result_items", self.graph_child_result_items),
            ("graph_child_result_bytes", self.graph_child_result_bytes),
            ("graph_per_root_children", self.graph_per_root_children),
            ("graph_per_root_in_flight", self.graph_per_root_in_flight),
            ("graph_per_root_bytes", self.graph_per_root_bytes),
            ("graph_total_bytes", self.graph_total_bytes),
            ("graph_reorder_window", self.graph_reorder_window),
        ] {
            if value == 0
                || value > tokio::sync::Semaphore::MAX_PERMITS
                || value > u32::MAX as usize
            {
                return Err(TaskSettingsError::bound(field, PERMIT_RANGE));
            }
        }
        if self.remote_running_concurrency.is_some_and(|value| {
            value == 0 || value > tokio::sync::Semaphore::MAX_PERMITS || value > u32::MAX as usize
        }) {
            return Err(TaskSettingsError::bound(
                "remote_running_concurrency",
                PERMIT_RANGE,
            ));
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
        self.validate_relationships()
    }

    fn validate_durations(&self) -> Result<(), TaskSettingsError> {
        let now = std::time::Instant::now();
        for (field, value) in [
            ("scheduled_horizon", self.scheduled_horizon),
            ("result_ttl", self.result_ttl),
            ("admission_deadline", self.admission_deadline),
            ("control_deadline", self.control_deadline),
            ("cron_resume_fence", self.cron_resume_fence),
            ("remote_execute_deadline", self.remote_execute_deadline),
            ("storage_lease_duration", self.storage_lease_duration),
            ("storage_poll_interval", self.storage_poll_interval),
            ("storage_startup_deadline", self.storage_startup_deadline),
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
        const DAY: Duration = Duration::from_secs(24 * 60 * 60);
        for (field, value, limit, text) in [
            (
                "storage_startup_deadline",
                self.storage_startup_deadline,
                Duration::from_secs(300),
                "must not exceed 300s",
            ),
            ("result_ttl", self.result_ttl, DAY, "must not exceed 24h"),
            (
                "remote_execute_deadline",
                self.remote_execute_deadline,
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
        if self.storage_poll_interval > self.storage_lease_duration / 3 {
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
                self.graph_per_root_children <= self.graph_child_items,
                "graph_per_root_children",
                NotAbove("graph_child_items"),
            ),
            (
                self.graph_per_root_in_flight <= self.graph_per_root_children,
                "graph_per_root_in_flight",
                NotAbove("graph_per_root_children"),
            ),
            (
                self.graph_per_root_in_flight <= self.running_concurrency,
                "graph_per_root_in_flight",
                NotAbove("running_concurrency"),
            ),
            (
                self.graph_reorder_window >= self.graph_per_root_in_flight,
                "graph_reorder_window",
                NotBelow("graph_per_root_in_flight"),
            ),
            (
                self.graph_reorder_window <= self.graph_per_root_children,
                "graph_reorder_window",
                NotAbove("graph_per_root_children"),
            ),
            (
                self.graph_per_root_bytes <= self.graph_total_bytes,
                "graph_per_root_bytes",
                NotAbove("graph_total_bytes"),
            ),
            (
                self.graph_child_payload_bytes <= self.graph_total_bytes,
                "graph_child_payload_bytes",
                NotAbove("graph_total_bytes"),
            ),
            (
                self.graph_child_result_bytes <= self.graph_total_bytes,
                "graph_child_result_bytes",
                NotAbove("graph_total_bytes"),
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
        if self.control_deadline > self.storage_lease_duration / 3 {
            return Err(TaskSettingsError::related(
                "control_deadline",
                TaskSettingRule::NotAboveThirdOf("storage_lease_duration"),
            ));
        }
        Ok(())
    }
}

const PERMIT_RANGE: &str = "must be in 1..=u32::MAX";
const DEADLINE_RANGE: &str = "must be non-zero and representable as a deadline";
