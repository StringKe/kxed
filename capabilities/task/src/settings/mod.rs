use std::collections::BTreeMap;
use std::time::Duration;

mod error;
mod queues;
mod validate;
pub use error::{TaskSettingRule, TaskSettingsError};
pub use queues::{QueueSettings, DEFAULT_TASK_QUEUE, MAX_TASK_QUEUES, MAX_TASK_QUEUE_NAME_BYTES};

/// 后台任务队列、容量配额、Cron 调度、Map 子图与持久化存储的运行期参数集合。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TaskSettings {
    pub ready_items: usize,
    pub ready_bytes: usize,
    pub scheduled_items: usize,
    pub scheduled_bytes: usize,
    pub scheduled_horizon: Duration,
    pub concurrency: usize,
    /// 入站远端执行的独立并发槽上限，避免入站负载饥饿本机子图协调器；`None` 时跟随 `concurrency`。
    pub remote_concurrency: Option<usize>,
    pub result_items: usize,
    pub result_bytes: usize,
    pub result_ttl: Duration,
    /// 死信记录的保留时长，到期后随终态结果统一回收。
    pub dead_letter_retention: Duration,
    pub idempotency_items: usize,
    pub idempotency_key_bytes: usize,
    pub cron_schedules: usize,
    pub cron_occurrences: usize,
    /// 单轮扫描到期 Cron 计划的条数上限（最大 32）。
    pub cron_scan_limit: usize,
    /// 持久模式下单条计划每轮推进的触发次数上限，`CronMisfire::CatchUp` 按此批次补跑积压（最大 32）。
    pub cron_catch_up_limit: usize,
    /// 归属由 `Owned` 切换为 `Foreign` 时单轮发送交接快照的计划数上限（最大 32）。
    pub cron_transfer_limit: usize,
    /// 调度器心跳间隔超过该阈值时判定进程发生过挂起，恢复后先向对端核验代次再继续触发（下限 1 秒）。
    pub cron_resume_fence: Duration,
    /// `CronMisfire::Skip` 策略下允许补触发的最大滞后宽限窗口，超出则跳过。
    pub cron_misfire_grace: Duration,
    /// 本进程 `App::cron` 声明代次，启动对账仅清理代次不高于该值的未声明计划；为 `0` 时由宿主填入构建时刻。
    pub cron_generation: u64,
    /// 是否参与 Cron 到期触发；为 `false` 时仅注册计划与推进游标，不产生任务准入。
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
    /// 单次控制操作超时；`None` 时取 1s 与 `storage_lease_duration / 3` 的较小者，通过 [`Self::control_timeout`] 读取。
    pub control_timeout: Option<Duration>,
    pub remote_execute_timeout: Duration,
    pub storage_lease_duration: Duration,
    /// 存储空闲轮询间隔；`None` 时取 100ms 与 `storage_lease_duration / 3` 的较小者，通过 [`Self::storage_poll_interval`] 读取。
    pub storage_poll_interval: Option<Duration>,
    /// 启动期存储探活、声明名称普查与 `TaskService::backlog()` 全表扫描的超时上限。
    pub storage_startup_timeout: Duration,
    /// 显式配置的队列列表，用于覆盖队列并发数或启停领取；指向未声明队列名时启动报错。
    pub queues: Vec<QueueSettings>,
    /// 未在 `queues` 中单独配置的非默认队列并发数；`None` 时跟随 `concurrency`。
    pub queues_default_concurrency: Option<usize>,
    /// 任务声明名到目标队列名的重路由映射表，对应配置 `tasks.routes`。
    pub routes: BTreeMap<String, String>,
    /// NormalTask 单次尝试慢日志告警阈值，按声明名每 10 秒限频一条；为零关闭，可由 `#[task(slow = "..")]` 覆盖。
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
