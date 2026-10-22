use std::collections::BTreeMap;
use std::time::Duration;

mod error;
mod queues;
mod validate;
pub use error::{TaskSettingRule, TaskSettingsError};
pub use queues::{QueueSettings, DEFAULT_TASK_QUEUE, MAX_TASK_QUEUES, MAX_TASK_QUEUE_NAME_BYTES};

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskSettings {
    pub ready_items: usize,
    pub ready_bytes: usize,
    pub scheduled_items: usize,
    pub scheduled_bytes: usize,
    pub scheduled_horizon: Duration,
    pub concurrency: usize,
    /// 入站远端执行使用独立于本机 scheduler 的并发 lane：共用一个信号量会让入站
    /// 流量饿死 graph coordinator。`None` 表示跟随 `concurrency`，此时
    /// 同时充当 coordinator 与 executor 的进程最坏并发是它的两倍。
    pub remote_concurrency: Option<usize>,
    pub result_items: usize,
    pub result_bytes: usize,
    pub result_ttl: Duration,
    /// 死信记录的保留期，到期后由与终态结果相同的回收路径删除。
    pub dead_letter_retention: Duration,
    pub idempotency_items: usize,
    pub idempotency_key_bytes: usize,
    pub cron_schedules: usize,
    pub cron_occurrences: usize,
    /// `take_due_owned` 单轮最多检查的 due schedule 数，上限 32。
    pub cron_scan_limit: usize,
    /// 持久模式每条计划每轮最多推进的 occurrence 数，`CronMisfire::CatchUp` 的积压按这个批次补跑；上限 32。
    pub cron_catch_up_limit: usize,
    /// `Owned -> Foreign` 翻转时，单轮最多向新 owner 发送 seen window handoff
    /// 的 schedule 数；上限 32，与 `cron_scan_limit` 共用同一个安全边界。
    pub cron_transfer_limit: usize,
    /// 调度器主循环两次心跳之间超过这个时长就判定本进程停摆过（SIGSTOP、
    /// 宿主挂起、长时间 GC）：恢复后先向对端重新确认，再决定要不要触发。
    /// 下限 1 秒，太小会把普通的调度抖动当成停摆。
    pub cron_resume_fence: Duration,
    /// `CronMisfire::Skip` 的计划里，最后一个到期 occurrence 落后存储时钟不超过它时照常触发，超过就跳过。
    pub cron_misfire_grace: Duration,
    /// 本进程 `App::cron` 声明的代次：启动对账不改写、也不取消更高代次声明的计划；0 时 facade 取构建时刻。
    pub cron_generation: u64,
    /// `false` 时本进程不参与 cron 触发（`take_due_owned` 只推进 cursor，
    /// 不产生 admission），但 `schedule_cron` 仍然正常注册，不报错。
    pub scheduling_enabled: bool,
    pub map_child_items: usize,
    pub map_child_payload_bytes: usize,
    pub map_child_result_items: usize,
    pub map_child_result_bytes: usize,
    pub map_per_root_children: usize,
    pub map_per_root_in_flight: usize,
    pub map_per_root_bytes: usize,
    pub map_total_bytes: usize,
    pub map_reorder_window: usize,
    pub admission_timeout: Duration,
    /// 单次控制操作的期限；`None` 取 1s 与 `storage_lease_duration / 3` 的较小者，读取用 [`Self::control_timeout`]。
    pub control_timeout: Option<Duration>,
    pub remote_execute_timeout: Duration,
    pub storage_lease_duration: Duration,
    /// 空闲时的领取间隔；`None` 取 100ms 与 `storage_lease_duration / 3` 的较小者，读取用 [`Self::storage_poll_interval`]。
    pub storage_poll_interval: Option<Duration>,
    /// 整表扫描的预算：start 时的存储健康检查与名字普查、`TaskService::backlog()`。
    /// 耗时随行数增长，不能套用单次控制操作的 `control_timeout`。
    pub storage_startup_timeout: Duration,
    /// 显式配置的队列：只用来改并发或关闭领取。`#[task(queue)]` 声明过的队列不配置也存在；配置了却没有任何声明的队列名启动失败。
    pub queues: Vec<QueueSettings>,
    /// 声明了但没在 `queues` 里配置的队列（`default` 除外）的并发；`None` 跟随 `concurrency`，与未配置的 `default` 相同。
    pub queues_default_concurrency: Option<usize>,
    /// 声明名 -> 队列名：把这个 Normal Task 改投到另一个已声明的队列，覆盖 `#[task(queue)]`；对应配置 `tasks.routes`。
    pub routes: BTreeMap<String, String>,
    /// 单次 Normal attempt 超过它时写一条 warn，每个声明名 10 秒至多一条；零关闭，`#[task(slow = "..")]` 逐声明覆盖。
    pub slow_threshold: Duration,
}

impl Default for TaskSettings {
    fn default() -> Self {
        Self {
            ready_items: 1_024,
            ready_bytes: 64 * 1_024 * 1_024,
            scheduled_items: 4_096,
            scheduled_bytes: 128 * 1_024 * 1_024,
            scheduled_horizon: Duration::from_secs(30 * 24 * 60 * 60),
            concurrency: 64,
            remote_concurrency: None,
            result_items: 4_096,
            result_bytes: 128 * 1_024 * 1_024,
            result_ttl: Duration::from_secs(5 * 60),
            dead_letter_retention: Duration::from_secs(7 * 24 * 60 * 60),
            idempotency_items: 4_096,
            idempotency_key_bytes: 1_024 * 1_024,
            cron_schedules: 1_024,
            cron_occurrences: 1_024,
            cron_scan_limit: 32,
            cron_catch_up_limit: 32,
            cron_transfer_limit: 32,
            cron_resume_fence: Duration::from_secs(3),
            cron_misfire_grace: Duration::from_secs(60),
            cron_generation: 0,
            scheduling_enabled: true,
            map_child_items: 4_096,
            map_child_payload_bytes: 128 * 1_024 * 1_024,
            map_child_result_items: 4_096,
            map_child_result_bytes: 128 * 1_024 * 1_024,
            map_per_root_children: 1_024,
            map_per_root_in_flight: 32,
            map_per_root_bytes: 64 * 1_024 * 1_024,
            map_total_bytes: 256 * 1_024 * 1_024,
            map_reorder_window: 64,
            admission_timeout: Duration::from_secs(1),
            control_timeout: None,
            remote_execute_timeout: Duration::from_secs(5),
            storage_lease_duration: Duration::from_secs(30),
            storage_poll_interval: None,
            storage_startup_timeout: Duration::from_secs(10),
            queues: Vec::new(),
            queues_default_concurrency: None,
            routes: BTreeMap::new(),
            slow_threshold: Duration::ZERO,
        }
    }
}

/// 未显式设置时的上限；租期调短时两者随 `storage_lease_duration / 3` 收窄，续租仍来得及。
const DEFAULT_CONTROL_TIMEOUT: Duration = Duration::from_secs(1);
const DEFAULT_STORAGE_POLL_INTERVAL: Duration = Duration::from_millis(100);

impl TaskSettings {
    pub fn control_timeout(&self) -> Duration {
        self.control_timeout
            .unwrap_or_else(|| DEFAULT_CONTROL_TIMEOUT.min(self.lease_third()))
    }

    pub fn storage_poll_interval(&self) -> Duration {
        self.storage_poll_interval
            .unwrap_or_else(|| DEFAULT_STORAGE_POLL_INTERVAL.min(self.lease_third()))
    }

    fn lease_third(&self) -> Duration {
        self.storage_lease_duration / 3
    }

    /// 暂时性存储失败后的重试间隔。idle poll 可以配得很长，一次超时不能让领取或结算停摆整轮 poll。
    pub(crate) fn storage_retry_backoff(&self) -> Duration {
        self.storage_poll_interval().min(self.control_timeout())
    }
}
