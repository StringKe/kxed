//! 控制行的读写入口：有持久存储时经 `TaskStore` 共享，显式内存模式落在本进程。

use super::super::TaskService;
use super::maintenance::MaintenanceSnapshot;
use crate::storage::{ControlKind, ControlRow, TaskStoreError};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio::time::Instant;

/// 控制行读写的失败；队列控制与维护各自转成自己的错误类型。
#[derive(Debug)]
pub(in crate::service) enum ControlFault {
    Timeout,
    Storage(TaskStoreError),
}

/// 控制面在本进程的部分：显式内存模式的控制行、刷新循环发布的维护快照，与没有持久存储时的本地维护文件。
pub(in crate::service) struct ControlState {
    local: LocalRows,
    pub(super) maintenance: watch::Sender<MaintenanceSnapshot>,
    pub(super) maintenance_file: OnceLock<PathBuf>,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            local: LocalRows::default(),
            maintenance: watch::Sender::new(MaintenanceSnapshot::Unloaded),
            maintenance_file: OnceLock::new(),
        }
    }
}

/// 显式内存模式的控制行：只在本进程生效，带期限的行按本机时钟到期。
#[derive(Default)]
struct LocalRows(Mutex<Vec<(ControlRow, Option<Instant>)>>);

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
    pub(super) async fn control_rows(&self) -> Result<Vec<ControlRow>, ControlFault> {
        match self.inner.durable.get() {
            Some(durable) => self.bounded(durable.store.control_rows()).await,
            None => Ok(self.inner.queue_control.local.rows()),
        }
    }

    /// 写入后立即读回并应用到本进程，其余进程在各自的下一个轮询间隔跟上。
    pub(super) async fn put_control(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> Result<(), ControlFault> {
        row.validate().map_err(ControlFault::Storage)?;
        match self.inner.durable.get() {
            Some(durable) => {
                self.bounded(durable.store.put_control(row, expires_in))
                    .await?
            }
            None => self.inner.queue_control.local.put(row, expires_in),
        }
        self.refresh_queue_control().await.map(drop)
    }

    pub(super) async fn delete_control(
        &self,
        kind: ControlKind,
        name: &str,
    ) -> Result<(), ControlFault> {
        match self.inner.durable.get() {
            Some(durable) => {
                self.bounded(durable.store.delete_control(kind, name.to_owned()))
                    .await?
            }
            None => self.inner.queue_control.local.delete(kind, name),
        }
        self.refresh_queue_control().await.map(drop)
    }

    async fn bounded<T>(
        &self,
        call: impl Future<Output = Result<T, TaskStoreError>>,
    ) -> Result<T, ControlFault> {
        tokio::time::timeout(self.inner.settings.control_deadline(), call)
            .await
            .map_err(|_| ControlFault::Timeout)?
            .map_err(ControlFault::Storage)
    }
}
