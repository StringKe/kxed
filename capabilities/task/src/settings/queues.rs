use super::{TaskSettings, TaskSettingsError};

/// 未声明队列的 Task 属于这个队列；配置里写同名队列可以给它单独设并发。
pub const DEFAULT_TASK_QUEUE: &str = "default";
/// 每个队列在持久模式下各占一条领取 lane，每条 lane 每个轮询间隔各领取一次。
pub const MAX_TASK_QUEUES: usize = 16;
pub const MAX_TASK_QUEUE_NAME_BYTES: usize = 64;

/// 一个队列组：属于它的 Normal Task 在本进程同时执行不超过 `concurrency` 个；
/// `consume = false` 时本进程不从持久存储领取这个队列，本机提交与入站远端执行仍受并发约束。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct QueueSettings {
    pub name: String,
    pub concurrency: usize,
    pub consume: bool,
}

impl QueueSettings {
    pub fn new(name: impl Into<String>, concurrency: usize) -> Self {
        Self {
            name: name.into(),
            concurrency,
            consume: true,
        }
    }

    pub fn with_consume(mut self, consume: bool) -> Self {
        self.consume = consume;
        self
    }
}

/// 队列名规则：1..=64 字节的 ASCII 字母、数字、`-`、`_` 或 `.`；`#[task(queue)]` 在编译期按同一规则校验。
const fn valid_queue_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_TASK_QUEUE_NAME_BYTES {
        return false;
    }
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if !(byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')) {
            return false;
        }
        index += 1;
    }
    true
}

impl TaskSettings {
    pub(super) fn validate_queues(&self) -> Result<(), TaskSettingsError> {
        if self.queues.len() > MAX_TASK_QUEUES {
            return Err(TaskSettingsError::bound(
                "queues",
                "must not configure more than 16 queues",
            ));
        }
        for (index, queue) in self.queues.iter().enumerate() {
            if !valid_queue_name(&queue.name) {
                return Err(TaskSettingsError::bound(
                    "queues",
                    "names must be 1..=64 ASCII letters, digits, '-', '_' or '.'",
                ));
            }
            if self.queues[..index]
                .iter()
                .any(|other| other.name == queue.name)
            {
                return Err(TaskSettingsError::bound("queues", "must not repeat a name"));
            }
            if queue.concurrency == 0 || queue.concurrency > self.running_concurrency {
                return Err(TaskSettingsError::bound(
                    "queues",
                    "concurrency must be in 1..=concurrency",
                ));
            }
        }
        Ok(())
    }

    /// 队列的配置；未配置的 `default` 队列返回 `None`，并发只受 `running_concurrency` 约束。
    pub(crate) fn queue(&self, name: &str) -> Option<&QueueSettings> {
        self.queues.iter().find(|queue| queue.name == name)
    }
}
