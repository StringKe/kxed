use super::{TaskSettings, TaskSettingsError};

/// 没写 `queue` 的 Task 属于这个队列；配置里写同名队列可以给它单独设并发。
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
        if self
            .default_queue_concurrency
            .is_some_and(|value| value == 0 || value > self.running_concurrency)
        {
            return Err(TaskSettingsError::bound(
                "default_queue_concurrency",
                "must be in 1..=running_concurrency",
            ));
        }
        Ok(())
    }

    /// 显式配置的队列；未配置时返回 `None`，并发见 [`Self::queue_concurrency`]。
    pub(crate) fn queue(&self, name: &str) -> Option<&QueueSettings> {
        self.queues.iter().find(|queue| queue.name == name)
    }

    /// 队列的有效并发：显式配置优先；未配置的 `default` 只受 `running_concurrency` 约束，其余声明过的队列取 `default_queue_concurrency`。
    pub(crate) fn queue_concurrency(&self, name: &str) -> usize {
        match self.queue(name) {
            Some(queue) => queue.concurrency,
            None if name == DEFAULT_TASK_QUEUE => self.running_concurrency,
            None => self
                .default_queue_concurrency
                .unwrap_or(self.running_concurrency),
        }
    }

    /// 配置了却不在 `declared` 里的第一个队列名；`default` 总视为已声明。拼错的队列名据此在启动前失败。
    pub(crate) fn undeclared_queue<'a>(&'a self, declared: &[&str]) -> Option<&'a str> {
        self.queues
            .iter()
            .map(|queue| queue.name.as_str())
            .find(|name| *name != DEFAULT_TASK_QUEUE && !declared.contains(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(queues: Vec<QueueSettings>, default: Option<usize>) -> TaskSettings {
        TaskSettings {
            running_concurrency: 8,
            graph_per_root_in_flight: 8,
            queues,
            default_queue_concurrency: default,
            ..TaskSettings::default()
        }
    }

    #[test]
    fn declared_queues_run_without_configuration() {
        let unconfigured = settings(Vec::new(), None);
        assert_eq!(unconfigured.queue_concurrency("reports"), 8);
        assert_eq!(unconfigured.queue_concurrency(DEFAULT_TASK_QUEUE), 8);
        let defaulted = settings(vec![QueueSettings::new("mail", 2)], Some(3));
        assert_eq!(defaulted.queue_concurrency("mail"), 2);
        assert_eq!(defaulted.queue_concurrency("reports"), 3);
        assert_eq!(defaulted.queue_concurrency(DEFAULT_TASK_QUEUE), 8);
        assert!(defaulted.validate().is_ok());
    }

    #[test]
    fn configured_queues_must_be_declared_and_the_default_concurrency_bounded() {
        let typo = settings(vec![QueueSettings::new("reprots", 2)], None);
        assert_eq!(typo.undeclared_queue(&["reports"]), Some("reprots"));
        assert_eq!(typo.undeclared_queue(&["reprots"]), None);
        let default = settings(vec![QueueSettings::new(DEFAULT_TASK_QUEUE, 2)], None);
        assert_eq!(default.undeclared_queue(&[]), None);
        for value in [0, 9] {
            let error = settings(Vec::new(), Some(value)).validate().unwrap_err();
            assert_eq!(error.field, "default_queue_concurrency");
        }
    }
}
