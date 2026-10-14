use super::{StoredTaskType, TaskStoreError};
use std::time::Duration;

/// `global_concurrency` 的上限；每个名额是存储里的一行占用。
pub const MAX_GLOBAL_CONCURRENCY: u32 = 1024;

/// 时间窗限速：每个窗口至多开始执行 `limit` 条，窗口从这一窗第一次开始执行时算起，共用 Task 存储的全部进程合计。
/// 窗口按整毫秒计，范围 1ms..=24h；`#[task(rate = "60/1m")]` 生成它。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TaskRate {
    limit: u32,
    window: Duration,
}

impl TaskRate {
    pub const fn new(limit: u32, window: Duration) -> Self {
        Self { limit, window }
    }

    pub const fn limit(&self) -> u32 {
        self.limit
    }

    pub const fn window(&self) -> Duration {
        self.window
    }

    pub fn window_millis(&self) -> Option<i64> {
        let millis = i64::try_from(self.window.as_millis()).ok()?;
        let whole = self.window.subsec_nanos().is_multiple_of(1_000_000);
        (whole && (1..=86_400_000).contains(&millis)).then_some(millis)
    }

    pub fn is_valid(&self) -> bool {
        self.limit > 0 && self.window_millis().is_some()
    }
}

/// 一个声明的跨进程限额；同一声明的主名与别名记录共用一份，存储按 `group` 命名它的计数与占用。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClaimLimit {
    /// 声明主名的键。
    pub group: u64,
    pub declarations: Vec<StoredTaskType>,
    pub rate: Option<TaskRate>,
    pub global_concurrency: Option<u32>,
}

impl ClaimLimit {
    pub fn validate(&self) -> Result<(), TaskStoreError> {
        let rate = self.rate.is_none_or(|rate| rate.is_valid());
        let concurrency = self
            .global_concurrency
            .is_none_or(|slots| (1..=MAX_GLOBAL_CONCURRENCY).contains(&slots));
        let declared =
            !self.declarations.is_empty() && self.declarations.iter().all(StoredTaskType::is_valid);
        if !rate
            || !concurrency
            || !declared
            || (self.rate.is_none() && self.global_concurrency.is_none())
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }

    pub fn covers(&self, kind: u64) -> bool {
        self.declarations
            .iter()
            .any(|declaration| declaration.kind == kind)
    }

    /// 存储里计数与占用的名字前缀：主名键的十六进制。
    pub fn name(&self) -> String {
        format!("{:016x}", self.group)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limit(rate: Option<TaskRate>, global_concurrency: Option<u32>) -> ClaimLimit {
        ClaimLimit {
            group: 7,
            declarations: vec![StoredTaskType {
                kind: 400,
                name: "limited".into(),
                version: 1,
            }],
            rate,
            global_concurrency,
        }
    }

    #[test]
    fn limits_are_bounded() {
        let minute = Duration::from_secs(60);
        assert!(limit(Some(TaskRate::new(60, minute)), None)
            .validate()
            .is_ok());
        assert!(limit(None, Some(MAX_GLOBAL_CONCURRENCY)).validate().is_ok());
        assert_eq!(
            limit(Some(TaskRate::new(60, minute)), None).name(),
            "0000000000000007"
        );
        for invalid in [
            limit(None, None),
            limit(Some(TaskRate::new(0, minute)), None),
            limit(Some(TaskRate::new(1, Duration::from_micros(1500))), None),
            limit(Some(TaskRate::new(1, Duration::from_secs(86_401))), None),
            limit(None, Some(0)),
            limit(None, Some(MAX_GLOBAL_CONCURRENCY + 1)),
        ] {
            assert_eq!(invalid.validate(), Err(TaskStoreError::InvalidRecord));
        }
    }
}
