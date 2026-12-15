//! 控制行的读写入口：有持久存储或只存控制行的共享库时经 `TaskStore` 共享，显式内存模式落在本进程。

use super::super::TaskService;
use super::maintenance::MaintenanceSnapshot;
use crate::task::storage::{ControlKind, ControlRow, TaskStore, TaskStoreError};
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::watch;
use tokio::time::Instant;

/// 没有打开 Task 存储、维护状态放在只存控制行的共享库时，服务进程读控制行的间隔。
pub(super) const SHARED_CONTROL_REFRESH: Duration = Duration::from_secs(1);

/// 控制行读写的失败；队列控制与维护各自转成自己的错误类型。
#[derive(Debug)]
pub(in crate::task::service) enum ControlFault {
    Timeout,
    Storage(TaskStoreError),
}

/// 本进程持有的控制面状态：显式内存控制行、维护快照通道、本地维护文件路径以及仅承载控制行的共享库。
pub(in crate::task::service) struct ControlState {
    local: LocalRows,
    pub(super) maintenance: watch::Sender<MaintenanceSnapshot>,
    pub(in crate::task::service) maintenance_file: OnceLock<PathBuf>,
    pub(in crate::task::service) shared: OnceLock<Arc<dyn TaskStore>>,
}

impl Default for ControlState {
    fn default() -> Self {
        Self {
            local: LocalRows::default(),
            maintenance: watch::Sender::new(MaintenanceSnapshot::Unloaded),
            maintenance_file: OnceLock::new(),
            shared: OnceLock::new(),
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
        row.until_unix_ms = millis.map_or(0, |millis| millis.as_millis() as i64);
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
    /// 有持久存储时是它，否则是只存控制行的共享库；两者都没有时为 `None`，控制行落在本进程。
    fn control_store(&self) -> Option<&Arc<dyn TaskStore>> {
        match self.inner.durable.get() {
            Some(durable) => Some(&durable.store),
            None => self.inner.queue_control.shared.get(),
        }
    }

    /// 控制行刷新间隔：仅挂接共享控制库时按秒轮询维护状态，不按 `storage_poll_interval` 高频读取业务库。
    pub(super) fn control_refresh_interval(&self) -> Duration {
        match (
            self.inner.durable.get(),
            self.inner.queue_control.shared.get(),
        ) {
            (None, Some(_)) => SHARED_CONTROL_REFRESH,
            _ => self.inner.settings.storage_poll_interval(),
        }
    }

    pub(super) async fn control_rows(&self) -> Result<Vec<ControlRow>, ControlFault> {
        match self.control_store() {
            Some(store) => self.bounded(store.control_rows()).await,
            None => Ok(self.inner.queue_control.local.rows()),
        }
    }

    /// 写入后立即读回并应用到本进程，其余进程在各自的下一个轮询间隔跟上。
    pub(in crate::task::service) async fn put_control(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> Result<(), ControlFault> {
        self.put_control_raw(row, expires_in).await?;
        self.refresh_queue_control().await.map(drop)
    }

    pub(super) async fn put_control_raw(
        &self,
        row: ControlRow,
        expires_in: Option<Duration>,
    ) -> Result<(), ControlFault> {
        row.validate().map_err(ControlFault::Storage)?;
        match self.control_store() {
            Some(store) => self.bounded(store.put_control(row, expires_in)).await,
            None => {
                self.inner.queue_control.local.put(row, expires_in);
                Ok(())
            }
        }
    }

    pub(in crate::task::service) async fn delete_control(
        &self,
        kind: ControlKind,
        name: &str,
    ) -> Result<(), ControlFault> {
        self.delete_control_raw(kind, name).await?;
        self.refresh_queue_control().await.map(drop)
    }

    pub(super) async fn delete_control_raw(
        &self,
        kind: ControlKind,
        name: &str,
    ) -> Result<(), ControlFault> {
        match self.control_store() {
            Some(store) => {
                self.bounded(store.delete_control(kind, name.to_owned()))
                    .await
            }
            None => {
                self.inner.queue_control.local.delete(kind, name);
                Ok(())
            }
        }
    }

    async fn bounded<T>(
        &self,
        call: impl Future<Output = Result<T, TaskStoreError>>,
    ) -> Result<T, ControlFault> {
        tokio::time::timeout(self.inner.settings.control_timeout(), call)
            .await
            .map_err(|_| ControlFault::Timeout)?
            .map_err(ControlFault::Storage)
    }
}
