use super::TaskStoreError;
use crate::task::TaskFuture;
use std::time::Duration;

pub const MAX_CONTROL_NAME_BYTES: usize = 128;
pub const MAX_CONTROL_PAYLOAD_BYTES: usize = 2048;
/// 带期限的控制行最长保留一年；更长的暂停不设期限，由 `resume` 结束。
pub const MAX_CONTROL_EXPIRY: Duration = Duration::from_secs(366 * 24 * 60 * 60);

/// 共享控制行的种类；编码值写进存储，只追加不改动。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ControlKind {
    /// `name` 是队列名，行存在即暂停领取。
    QueuePause,
    /// `name` 是队列名，`state` 是覆盖配置的并发数。
    QueueConcurrency,
    /// 应用维护状态，`name` 固定为 [`MAINTENANCE_ROW`]，`payload` 由上层编码。
    Maintenance,
    /// `fabric.discovery.mode = "storage"` 的节点种子心跳，`name` 编码集群与节点标识，`payload` 为 `gossip_advertise`。
    PeerSeed,
    /// `name` 是 Cron 计划 ID 文本，行存在即暂停该计划的调度触发。
    CronPause,
}

/// 维护状态行的 `name`：每个 namespace 只有一行。
pub const MAINTENANCE_ROW: &str = "app";

impl ControlKind {
    pub const fn code(self) -> i64 {
        match self {
            Self::QueuePause => 1,
            Self::QueueConcurrency => 2,
            Self::Maintenance => 3,
            Self::PeerSeed => 8,
            Self::CronPause => 9,
        }
    }

    pub const fn from_code(code: i64) -> Option<Self> {
        match code {
            1 => Some(Self::QueuePause),
            2 => Some(Self::QueueConcurrency),
            3 => Some(Self::Maintenance),
            8 => Some(Self::PeerSeed),
            9 => Some(Self::CronPause),
            _ => None,
        }
    }
}

/// 一条共享控制行，主键是 namespace 加 `(kind, name)`。各进程按 `storage_poll_interval` 读回并应用到本机。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ControlRow {
    pub kind: ControlKind,
    pub name: String,
    pub state: i64,
    pub payload: String,
    /// 存储时钟的到期时刻，0 表示不过期；写入时由 `put_control` 的 `expires_in` 决定，这里的值被忽略。
    pub until_unix_ms: i64,
}

impl ControlRow {
    pub fn new(kind: ControlKind, name: impl Into<String>) -> Self {
        Self {
            kind,
            name: name.into(),
            state: 0,
            payload: String::new(),
            until_unix_ms: 0,
        }
    }

    pub fn with_state(mut self, state: i64) -> Self {
        self.state = state;
        self
    }

    pub fn with_payload(mut self, payload: impl Into<String>) -> Self {
        self.payload = payload.into();
        self
    }

    pub fn validate(&self) -> Result<(), TaskStoreError> {
        if !valid_name(&self.name)
            || self.state < 0
            || self.payload.len() > MAX_CONTROL_PAYLOAD_BYTES
            || !self.payload.bytes().all(|byte| byte.is_ascii_graphic())
        {
            return Err(TaskStoreError::InvalidRecord);
        }
        Ok(())
    }
}

pub(crate) fn valid_name(name: &str) -> bool {
    (1..=MAX_CONTROL_NAME_BYTES).contains(&name.len())
        && name.bytes().all(|byte| byte.is_ascii_graphic())
}

/// `put_control` 的期限换算成毫秒：`None` 为 0（不过期），其余须在 1ms..=[`MAX_CONTROL_EXPIRY`]。
pub fn expiry_ms(expires_in: Option<Duration>) -> Result<i64, TaskStoreError> {
    let Some(expires_in) = expires_in else {
        return Ok(0);
    };
    let millis =
        i64::try_from(expires_in.as_millis()).map_err(|_| TaskStoreError::InvalidRecord)?;
    if millis == 0 || expires_in > MAX_CONTROL_EXPIRY {
        return Err(TaskStoreError::InvalidRecord);
    }
    Ok(millis)
}

/// 没有共享控制面的存储对写入的答复：调用方据此知道暂停没有生效，而不是静默成功。
pub(super) fn unsupported<'a, T: Send + 'a>() -> TaskFuture<'a, Result<T, TaskStoreError>> {
    Box::pin(std::future::ready(Err(TaskStoreError::UnsupportedBackend)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_bound_their_name_payload_and_expiry() {
        let row = ControlRow::new(ControlKind::QueuePause, "reports");
        assert!(row.validate().is_ok());
        for kind in [
            ControlKind::QueuePause,
            ControlKind::QueueConcurrency,
            ControlKind::Maintenance,
            ControlKind::PeerSeed,
            ControlKind::CronPause,
        ] {
            assert_eq!(ControlKind::from_code(kind.code()), Some(kind));
        }
        assert_eq!(ControlKind::from_code(4), None);
        assert_eq!(ControlKind::from_code(10), None);
        let invalid = [
            ControlRow::new(ControlKind::QueuePause, ""),
            ControlRow::new(ControlKind::QueuePause, "two words"),
            row.clone().with_state(-1),
            row.clone()
                .with_payload("x".repeat(MAX_CONTROL_PAYLOAD_BYTES + 1)),
            row.with_payload("line\nbreak"),
        ];
        for row in invalid {
            assert_eq!(row.validate(), Err(TaskStoreError::InvalidRecord));
        }
        assert_eq!(expiry_ms(None), Ok(0));
        assert_eq!(expiry_ms(Some(Duration::from_millis(1))), Ok(1));
        for invalid in [Duration::ZERO, MAX_CONTROL_EXPIRY + Duration::from_secs(1)] {
            assert_eq!(expiry_ms(Some(invalid)), Err(TaskStoreError::InvalidRecord));
        }
    }
}
