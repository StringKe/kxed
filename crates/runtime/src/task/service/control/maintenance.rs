//! 应用 HTTP 维护模式状态管理：复用任务存储的共享控制行跨进程传播，由队列控制刷新循环同步发布快照以供 HTTP 层无查询订阅。

use super::super::TaskService;
use super::maintenance_file;
use super::rows::ControlFault;
use crate::task::storage::{
    ControlKind, ControlRow, TaskStoreError, MAINTENANCE_ROW, MAX_CONTROL_PAYLOAD_BYTES,
};
use kxed_core::{AppErr, CallFailure, FailureClass, StatusCode};
use std::path::PathBuf;
use tokio::sync::watch;

/// 放行口令的长度范围；放行入口在 Security 限流之外，只有维护 stage 自己的入口限流，口令要长到无法枚举。
const MIN_BYPASS_SECRET_BYTES: usize = 32;
const MAX_BYPASS_SECRET_BYTES: usize = 128;
const BYPASS_CONTEXT: &str = "kxed 2026-10 maintenance bypass cookie";

/// 应用的维护状态。facade 的 HTTP 维护 stage 读它决定是否回 503；Task、Cron 与队列领取不受它影响。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Maintenance {
    retry_after_secs: Option<u32>,
    message: Option<String>,
    bypass: Option<[u8; 32]>,
}

impl Maintenance {
    pub fn new() -> Self {
        Self::default()
    }

    /// 维护响应的 `Retry-After` 秒数，不设时由读取方取缺省值。
    pub fn with_retry_after(mut self, secs: u32) -> Self {
        self.retry_after_secs = Some(secs);
        self
    }

    pub fn with_message(mut self, message: impl Into<String>) -> Self {
        self.message = Some(message.into());
        self
    }

    /// 放行口令：32 到 128 个 A-Z、a-z、0-9、`-`、`_` 字符。共享控制行只存 [`bypass_token`](Self::bypass_token) 的 hash，读到控制行的一方得不到口令，也算不出放行 cookie。
    pub fn with_bypass_secret(mut self, secret: &str) -> Result<Self, MaintenanceError> {
        let allowed = secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        let length = MIN_BYPASS_SECRET_BYTES..=MAX_BYPASS_SECRET_BYTES;
        if !allowed || !length.contains(&secret.len()) {
            return Err(MaintenanceError::InvalidBypassSecret);
        }
        self.bypass = Some(*blake3::hash(&Self::bypass_token(secret)).as_bytes());
        Ok(self)
    }

    /// 64 个十六进制字符的随机口令，取自两个 v4 uuid 的 244 个随机位，来源是操作系统随机数；`./app down --secret` 用它。
    pub fn generate_bypass_secret() -> String {
        let (first, second) = (uuid::Uuid::new_v4(), uuid::Uuid::new_v4());
        format!("{}{}", first.simple(), second.simple())
    }

    /// 由口令派生的放行 cookie 值。
    pub fn bypass_token(secret: &str) -> [u8; 32] {
        blake3::derive_key(BYPASS_CONTEXT, secret.as_bytes())
    }

    pub fn retry_after_secs(&self) -> Option<u32> {
        self.retry_after_secs
    }

    pub fn message(&self) -> Option<&str> {
        self.message.as_deref()
    }

    /// 放行 cookie 值的 blake3 hash；没有设口令时为 `None`。
    pub fn bypass_digest(&self) -> Option<[u8; 32]> {
        self.bypass
    }
}

#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum MaintenanceError {
    #[error(
        "the maintenance bypass secret must be 32 to 128 characters of A-Z, a-z, 0-9, - and _"
    )]
    InvalidBypassSecret,
    #[error("the maintenance message does not fit the control row; shorten it")]
    MessageTooLarge,
    #[error("reading or writing the maintenance state timed out")]
    Timeout,
    #[error("{0}")]
    Storage(#[source] TaskStoreError),
    /// 没有打开 Task 存储时维护状态在工作目录的文件里，读写它失败。
    #[error("the maintenance file {path} cannot be read or written: {reason}")]
    File { path: String, reason: String },
}

/// 存储与超时沿用 Task 控制面；维护文件读写失败时文件没有改动，原样重试可能成功。
impl CallFailure for MaintenanceError {
    fn code(&self) -> &'static str {
        match self {
            Self::Storage(error) => crate::task::TaskControlError::Storage(*error).code(),
            Self::Timeout => crate::task::TaskControlError::Timeout.code(),
            Self::File { .. } => "maintenance_unavailable",
            Self::InvalidBypassSecret | Self::MessageTooLarge => "maintenance_invalid",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Storage(error) => error.class(),
            Self::Timeout => crate::task::TaskControlError::Timeout.class(),
            Self::File { .. } => FailureClass::NotExecuted,
            Self::InvalidBypassSecret | Self::MessageTooLarge => FailureClass::Settled,
        }
    }
}

/// 口令与文案不合规是调用方的问题，回 400；存储错误沿用 Task 控制面的映射。
impl From<MaintenanceError> for AppErr {
    fn from(error: MaintenanceError) -> Self {
        match error {
            MaintenanceError::Storage(store) => {
                crate::task::TaskControlError::Storage(store).into()
            }
            MaintenanceError::Timeout => crate::task::TaskControlError::Timeout.into(),
            file @ MaintenanceError::File { .. } => {
                AppErr::new(StatusCode::SERVICE_UNAVAILABLE, file.to_string())
                    .with_code(file.code())
                    .with_failure(&file)
            }
            invalid => AppErr::new(StatusCode::BAD_REQUEST, invalid.to_string())
                .with_code(invalid.code())
                .with_failure(&invalid),
        }
    }
}

impl From<ControlFault> for MaintenanceError {
    fn from(fault: ControlFault) -> Self {
        match fault {
            ControlFault::Timeout => Self::Timeout,
            ControlFault::Storage(error) => Self::Storage(error),
        }
    }
}

/// [`TaskService::maintenance_updates`] 发布的快照。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MaintenanceSnapshot {
    /// 进程启动后还没读过控制行：读取方等第一次结果，刚执行过 `down` 的应用不会先放行一批请求。
    Unloaded,
    /// `None` 表示没有进入维护。第一次就读失败时按未维护发布，存储故障不让整个站点下线。
    Loaded(Option<Maintenance>),
}

impl TaskService {
    /// 当前的维护状态，`None` 表示应用没有进入维护。每次调用读一次存储；按请求判定的一方订阅 [`maintenance_updates`](Self::maintenance_updates)。
    pub async fn maintenance(&self) -> Result<Option<Maintenance>, MaintenanceError> {
        match self.local_maintenance_file() {
            Some(path) => decode_payload(maintenance_file::read(path).await?.as_deref()),
            None => decode(&self.control_rows().await?),
        }
    }

    /// 进入或结束维护：`Some` 写入维护状态，`None` 清除。共用 Task 存储或共享控制库的进程都读到同一份；两者都没有而宿主给了本地维护文件时，同一工作目录的进程读到同一份。
    pub async fn set_maintenance(
        &self,
        maintenance: Option<Maintenance>,
    ) -> Result<(), MaintenanceError> {
        let payload = match maintenance {
            Some(maintenance) => Some(encode(&maintenance)?),
            None => None,
        };
        if let Some(path) = self.local_maintenance_file() {
            maintenance_file::write(path, payload).await?;
            return Ok(self.refresh_queue_control().await.map(drop)?);
        }
        let Some(payload) = payload else {
            return Ok(self
                .delete_control(ControlKind::Maintenance, MAINTENANCE_ROW)
                .await?);
        };
        let row = ControlRow::new(ControlKind::Maintenance, MAINTENANCE_ROW).with_payload(payload);
        Ok(self.put_control(row, None).await?)
    }

    /// 没有持久存储时维护状态改存这个本地文件，命令进程与同一工作目录的服务进程因此读写同一份。
    #[cfg(test)]
    pub(crate) fn attach_maintenance_file(&self, path: PathBuf) {
        let _ = self.inner.queue_control.maintenance_file.set(path);
    }

    /// 没有持久存储时维护状态改存这个库的共享控制行，优先于本地文件；库只用来存控制行，不当 Task 存储。
    #[cfg(all(test, feature = "task-sql"))]
    pub(crate) fn attach_maintenance_store(
        &self,
        store: std::sync::Arc<dyn crate::task::storage::TaskStore>,
    ) {
        let _ = self.inner.queue_control.shared.set(store);
    }

    /// 命令进程写下的维护状态能到达服务进程：持久存储、只存控制行的共享库，或本地文件。
    pub(crate) fn maintenance_shared(&self) -> bool {
        self.inner.durable.get().is_some()
            || self.inner.queue_control.shared.get().is_some()
            || self.local_maintenance_file().is_some()
    }

    /// 维护状态所在的本地文件：没有持久存储与共享控制库、宿主给了维护文件时为 `Some`，此时只有读同一文件的进程跟随；`None` 表示维护状态在共享控制行里。
    pub fn local_maintenance_file(&self) -> Option<PathBuf> {
        let file = self.inner.queue_control.maintenance_file.get();
        let shared =
            self.inner.durable.get().is_some() || self.inner.queue_control.shared.get().is_some();
        file.filter(|_| !shared).cloned()
    }

    /// 本进程的维护快照。刷新循环每个 `tasks.storage.poll_interval` 读一次控制行（只存控制行的共享库每秒一次），内容变化时才通知；读取失败时保持上一次的结论。service 被丢弃后 `changed()` 返回错误。
    pub fn maintenance_updates(&self) -> watch::Receiver<MaintenanceSnapshot> {
        self.inner.queue_control.maintenance.subscribe()
    }

    /// 每次读控制行之后调用；`None` 是这一轮没有读到。维护行或维护文件解不开与读不到同样处理。
    pub(super) async fn publish_maintenance(&self, rows: Option<&[ControlRow]>) {
        let read = match self.local_maintenance_file() {
            Some(path) => maintenance_file::read(path)
                .await
                .ok()
                .map(|payload| decode_payload(payload.as_deref())),
            None => rows.map(decode),
        };
        let sender = &self.inner.queue_control.maintenance;
        match read {
            Some(Ok(maintenance)) => {
                let next = MaintenanceSnapshot::Loaded(maintenance);
                sender.send_if_modified(|current| {
                    let changed = *current != next;
                    if changed {
                        *current = next;
                    }
                    changed
                });
            }
            Some(Err(_)) | None => {
                sender.send_if_modified(|current| {
                    let first = *current == MaintenanceSnapshot::Unloaded;
                    if first {
                        *current = MaintenanceSnapshot::Loaded(None);
                    }
                    first
                });
            }
        }
    }
}

fn encode(maintenance: &Maintenance) -> Result<String, MaintenanceError> {
    postcard::to_stdvec(maintenance)
        .map(const_hex::encode)
        .ok()
        .filter(|payload| payload.len() <= MAX_CONTROL_PAYLOAD_BYTES)
        .ok_or(MaintenanceError::MessageTooLarge)
}

fn decode(rows: &[ControlRow]) -> Result<Option<Maintenance>, MaintenanceError> {
    let row = rows
        .iter()
        .find(|row| row.kind == ControlKind::Maintenance && row.name == MAINTENANCE_ROW);
    decode_payload(row.map(|row| row.payload.as_str()))
}

fn decode_payload(payload: Option<&str>) -> Result<Option<Maintenance>, MaintenanceError> {
    let Some(payload) = payload else {
        return Ok(None);
    };
    const_hex::decode(payload)
        .ok()
        .and_then(|bytes| postcard::from_bytes(&bytes).ok())
        .map(Some)
        .ok_or(MaintenanceError::Storage(TaskStoreError::CorruptRecord))
}
