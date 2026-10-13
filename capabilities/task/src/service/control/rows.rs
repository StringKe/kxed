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

/// 应用的维护状态。facade 的 HTTP 维护 stage 读它决定是否回 503；Task、Cron 与队列领取不受它影响。
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Maintenance {
    /// 维护响应的 `Retry-After` 秒数。
    pub retry_after_secs: Option<u32>,
    /// 放行口令：持有它的请求在维护期间照常进入应用。
    pub secret: Option<String>,
    pub message: Option<String>,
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
