//! 控制行的读写入口与应用维护状态：有持久存储时经 `TaskStore` 共享，显式内存模式落在本进程。

use super::super::TaskService;
use super::queues::QueueControlError;
use crate::storage::{
    ControlKind, ControlRow, TaskStoreError, MAINTENANCE_ROW, MAX_CONTROL_PAYLOAD_BYTES,
};
use std::future::Future;
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::time::Instant;

/// 放行口令的长度范围；放行入口在 Security 限流之外，口令要长到无法枚举。
const MIN_BYPASS_SECRET_BYTES: usize = 16;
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

    /// 放行口令：16 到 128 个 A-Z、a-z、0-9、`-`、`_` 字符。共享控制行只存 [`bypass_token`](Self::bypass_token) 的 hash，
    /// 读到控制行的一方得不到口令，也算不出放行 cookie。
    pub fn with_bypass_secret(mut self, secret: &str) -> Result<Self, QueueControlError> {
        let allowed = secret
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_');
        let length = MIN_BYPASS_SECRET_BYTES..=MAX_BYPASS_SECRET_BYTES;
        if !allowed || !length.contains(&secret.len()) {
            return Err(QueueControlError::InvalidBypassSecret);
        }
        self.bypass = Some(*blake3::hash(&Self::bypass_token(secret)).as_bytes());
        Ok(self)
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

/// 显式内存模式的控制行：只在本进程生效，带期限的行按本机时钟到期。
#[derive(Default)]
pub(in crate::service) struct LocalRows(Mutex<Vec<(ControlRow, Option<Instant>)>>);

impl LocalRows {
    fn lock(&self) -> MutexGuard<'_, Vec<(ControlRow, Option<Instant>)>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn rows(&self) -> Vec<ControlRow> {
        let now = Instant::now();
        let mut rows = self.lock();
        rows.retain(|(_, until)| until.is_none_or(|until| until > now));
        rows.iter().map(|(row, _)| row.clone()).collect()
    }

    fn put(&self, mut row: ControlRow, expires_in: Option<Duration>) {
        let wall = expires_in.and_then(|expires_in| SystemTime::now().checked_add(expires_in));
        let millis = wall.and_then(|at| at.duration_since(UNIX_EPOCH).ok());
        row.until_unix_millis = millis.map_or(0, |millis| millis.as_millis() as i64);
        let until = expires_in.map(|expires_in| Instant::now() + expires_in);
        self.delete(row.kind, &row.name);
        self.lock().push((row, until));
    }

    fn delete(&self, kind: ControlKind, name: &str) {
        self.lock()
            .retain(|(row, _)| row.kind != kind || row.name != name);
    }
}

impl TaskService {
    pub(super) async fn control_rows(&self) -> Result<Vec<ControlRow>, QueueControlError> {
        match self.inner.durable.get() {
            Some(durable) => self.bounded(durable.store.control_rows()).await,
            None => Ok(self.inner.queue_control.rows()),
        }
    }

    /// 写入后立即读回并应用到本进程，其余进程在各自的下一个轮询间隔跟上。
    pub(super) async fn put_control(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> Result<(), QueueControlError> {
        row.validate().map_err(QueueControlError::Storage)?;
        match self.inner.durable.get() {
            Some(durable) => {
                self.bounded(durable.store.put_control(row, expires_in))
                    .await?
            }
            None => self.inner.queue_control.put(row, expires_in),
        }
        self.refresh_queue_control().await.map(drop)
    }

    pub(super) async fn delete_control(
        &self,
        kind: ControlKind,
        name: &str,
    ) -> Result<(), QueueControlError> {
        match self.inner.durable.get() {
            Some(durable) => {
                self.bounded(durable.store.delete_control(kind, name.to_owned()))
                    .await?
            }
            None => self.inner.queue_control.delete(kind, name),
        }
        self.refresh_queue_control().await.map(drop)
    }

    async fn bounded<T>(
        &self,
        call: impl Future<Output = Result<T, TaskStoreError>>,
    ) -> Result<T, QueueControlError> {
        tokio::time::timeout(self.inner.settings.control_deadline(), call)
            .await
            .map_err(|_| QueueControlError::Timeout)?
            .map_err(QueueControlError::Storage)
    }

    /// 当前的维护状态，`None` 表示应用没有进入维护。每次调用读一次存储，按请求调用的一方自己缓存。
    pub async fn maintenance(&self) -> Result<Option<Maintenance>, QueueControlError> {
        let rows = self.control_rows().await?;
        let Some(row) = rows
            .into_iter()
            .find(|row| row.kind == ControlKind::Maintenance && row.name == MAINTENANCE_ROW)
        else {
            return Ok(None);
        };
        const_hex::decode(&row.payload)
            .ok()
            .and_then(|bytes| postcard::from_bytes(&bytes).ok())
            .map(Some)
            .ok_or(QueueControlError::Storage(TaskStoreError::CorruptRecord))
    }

    /// 进入或结束维护：`Some` 写入维护状态，`None` 清除。共用 Task 存储的进程都读到同一份。
    pub async fn set_maintenance(
        &self,
        maintenance: Option<Maintenance>,
    ) -> Result<(), QueueControlError> {
        let Some(maintenance) = maintenance else {
            return self
                .delete_control(ControlKind::Maintenance, MAINTENANCE_ROW)
                .await;
        };
        let payload = postcard::to_stdvec(&maintenance)
            .map(const_hex::encode)
            .ok()
            .filter(|payload| payload.len() <= MAX_CONTROL_PAYLOAD_BYTES)
            .ok_or(QueueControlError::MaintenanceTooLarge)?;
        let row = ControlRow::new(ControlKind::Maintenance, MAINTENANCE_ROW).with_payload(payload);
        self.put_control(row, None).await
    }
}
