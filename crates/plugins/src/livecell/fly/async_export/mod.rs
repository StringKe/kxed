//! Fly 异步大表导出闭环：后台任务执行导出、写入下载对象并经 `PanelNotificationSource` 向发起运维人员推送带下载入口的站内信通知（附审计钩子）。

mod inbox;
mod sink;
#[cfg(test)]
mod tests;

pub use inbox::FlyExportInbox;
pub use sink::{AsyncExportSink, MemoryExportSink, StoredExport};

use kxed_livecell::fly::resource::transfer::{ExportSheetPayload, TransferFormats};
use kxed_livecell::fly::{ActionScope, PanelNotification, ResourceAction};
use kxed_livecell::sdui::{Action, Color, ComponentFuture, Text, Viewer};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime};
use tokio::task::JoinHandle;

/// Fly 列表页头异步导出动作工厂。
pub struct AsyncExportAction;

impl AsyncExportAction {
    /// 动作名为 `async_export`，提交后台导出任务并在完成后推送站内信下载入口。
    pub fn make() -> ResourceAction {
        ResourceAction::new("async_export", ActionScope::Page)
            .configure(|action: Action| action.label("Async Export").color(Color::Default))
    }

    /// 指定目标格式（如 `"xlsx"` / `"csv"`）的后台导出动作。
    pub fn with_format(format: &str, label: impl Into<Text>) -> ResourceAction {
        let format_id = format.trim().to_ascii_lowercase();
        let name = format!("async_export-{format_id}");
        let label = label.into();
        ResourceAction::new(name, ActionScope::Page)
            .configure(|action: Action| action.label(label).color(Color::Default))
    }
}

/// 异步导出任务状态。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AsyncExportStatus {
    Pending,
    Running,
    Completed {
        row_count: u64,
        byte_len: usize,
        object_key: String,
        download_url: String,
    },
    Failed {
        error: String,
    },
}

/// 后台异步导出任务快照。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AsyncExportJob {
    pub job_id: String,
    pub resource: String,
    pub format_id: String,
    pub filename: String,
    pub query: Option<String>,
    pub actor_id: String,
    pub tenant: Option<String>,
    pub status: AsyncExportStatus,
}

/// 异步导出审计事件载荷。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsyncExportAuditEvent {
    pub job_id: String,
    pub resource: String,
    pub format_id: String,
    pub actor_id: String,
    pub tenant: Option<String>,
    pub row_count: u64,
    pub byte_len: usize,
    pub download_url: Option<String>,
    pub succeeded: bool,
    pub error: Option<String>,
    pub elapsed_ms: u64,
}

/// 异步导出完成通知投递接口（默认由 [`FlyExportInbox`] 实现并接入 `PanelNotificationSource`）。
pub trait AsyncExportNotifier: Send + Sync + 'static {
    fn notify<'a>(
        &'a self,
        job: &'a AsyncExportJob,
        notification: PanelNotification,
    ) -> ComponentFuture<'a, Result<(), String>>;
}

/// 已提交的后台导出任务句柄。
pub struct AsyncExportHandle {
    pub job_id: String,
    task: JoinHandle<AsyncExportJob>,
}

impl AsyncExportHandle {
    pub async fn wait(self) -> Result<AsyncExportJob, String> {
        self.task.await.map_err(|error| error.to_string())
    }
}

type AuditHook = Arc<dyn Fn(AsyncExportAuditEvent) + Send + Sync>;

/// Fly 异步导出编排器：提交后台任务、生成单/多 Sheet 导出文件、落盘并返回下载入口、发站内信并触发审计钩子。
#[derive(Clone)]
pub struct AsyncExportRunner {
    formats: TransferFormats,
    sink: Arc<dyn AsyncExportSink>,
    notifier: Arc<dyn AsyncExportNotifier>,
    audit: Option<AuditHook>,
    jobs: Arc<Mutex<BTreeMap<String, AsyncExportJob>>>,
    seq: Arc<AtomicU64>,
}

impl AsyncExportRunner {
    pub fn new(
        formats: TransferFormats,
        sink: Arc<dyn AsyncExportSink>,
        notifier: Arc<dyn AsyncExportNotifier>,
    ) -> Self {
        Self {
            formats,
            sink,
            notifier,
            audit: None,
            jobs: Arc::new(Mutex::new(BTreeMap::new())),
            seq: Arc::new(AtomicU64::new(1)),
        }
    }

    pub fn with_audit_hook(
        mut self,
        hook: impl Fn(AsyncExportAuditEvent) + Send + Sync + 'static,
    ) -> Self {
        self.audit = Some(Arc::new(hook));
        self
    }

    pub fn job(&self, job_id: &str) -> Option<AsyncExportJob> {
        self.jobs
            .lock()
            .expect("async export jobs lock poisoned")
            .get(job_id)
            .cloned()
    }

    /// 提交后台导出任务（支持单 Sheet 与多 Sheet）。
    pub fn submit_sheets<F, Fut>(
        &self,
        viewer: &Viewer,
        resource: impl Into<String>,
        format_id: impl Into<String>,
        filename: impl Into<String>,
        query: Option<String>,
        produce: F,
    ) -> AsyncExportHandle
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<Vec<ExportSheetPayload>, String>> + Send + 'static,
    {
        let id_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let job_id = format!("export-{id_num}");
        let job = AsyncExportJob {
            job_id: job_id.clone(),
            resource: resource.into(),
            format_id: format_id.into(),
            filename: filename.into(),
            query,
            actor_id: viewer.subject().unwrap_or("anonymous").to_owned(),
            tenant: viewer.tenant().map(str::to_owned),
            status: AsyncExportStatus::Pending,
        };
        self.save_job(&job);

        let runner = self.clone();
        let task = tokio::spawn(async move { runner.execute(job, produce).await });
        AsyncExportHandle { job_id, task }
    }

    async fn execute<F, Fut>(&self, mut job: AsyncExportJob, produce: F) -> AsyncExportJob
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<Vec<ExportSheetPayload>, String>> + Send + 'static,
    {
        let started = Instant::now();
        job.status = AsyncExportStatus::Running;
        self.save_job(&job);

        let outcome = self.run_export(&job, produce).await;
        let elapsed_ms = started.elapsed().as_millis() as u64;

        match outcome {
            Ok((stored, row_count)) => {
                job.status = AsyncExportStatus::Completed {
                    row_count,
                    byte_len: stored.byte_len,
                    object_key: stored.object_key.clone(),
                    download_url: stored.download_url.clone(),
                };
                self.save_job(&job);
                let notice = PanelNotification {
                    id: format!("notice-{}", job.job_id),
                    title: Text::plain(format!("{} export ready", job.resource)),
                    body: Some(Text::plain(format!(
                        "{} ({row_count} rows) is ready for download.",
                        job.filename
                    ))),
                    url: Some(stored.download_url.clone()),
                    read_at: None,
                    created_at: SystemTime::now(),
                };
                let _ = self.notifier.notify(&job, notice).await;
                self.emit_audit(AsyncExportAuditEvent {
                    job_id: job.job_id.clone(),
                    resource: job.resource.clone(),
                    format_id: job.format_id.clone(),
                    actor_id: job.actor_id.clone(),
                    tenant: job.tenant.clone(),
                    row_count,
                    byte_len: stored.byte_len,
                    download_url: Some(stored.download_url),
                    succeeded: true,
                    error: None,
                    elapsed_ms,
                });
            }
            Err(error) => {
                job.status = AsyncExportStatus::Failed {
                    error: error.clone(),
                };
                self.save_job(&job);
                let notice = PanelNotification {
                    id: format!("notice-{}", job.job_id),
                    title: Text::plain(format!("{} export failed", job.resource)),
                    body: Some(Text::plain(error.clone())),
                    url: None,
                    read_at: None,
                    created_at: SystemTime::now(),
                };
                let _ = self.notifier.notify(&job, notice).await;
                self.emit_audit(AsyncExportAuditEvent {
                    job_id: job.job_id.clone(),
                    resource: job.resource.clone(),
                    format_id: job.format_id.clone(),
                    actor_id: job.actor_id.clone(),
                    tenant: job.tenant.clone(),
                    row_count: 0,
                    byte_len: 0,
                    download_url: None,
                    succeeded: false,
                    error: Some(error),
                    elapsed_ms,
                });
            }
        }
        job
    }

    async fn run_export<F, Fut>(
        &self,
        job: &AsyncExportJob,
        produce: F,
    ) -> Result<(StoredExport, u64), String>
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = Result<Vec<ExportSheetPayload>, String>> + Send + 'static,
    {
        let format = self
            .formats
            .find_export(&job.format_id)
            .ok_or_else(|| format!("unsupported export format `{}`", job.format_id))?
            .clone();
        let sheets = produce().await?;
        let row_count: u64 = sheets.iter().map(|sheet| sheet.rows.len() as u64).sum();
        let bytes = format.export_multi_sheet(&sheets)?;
        let stored = self.sink.store(job, format.content_type(), bytes).await?;
        Ok((stored, row_count))
    }

    fn save_job(&self, job: &AsyncExportJob) {
        self.jobs
            .lock()
            .expect("async export jobs lock poisoned")
            .insert(job.job_id.clone(), job.clone());
    }

    fn emit_audit(&self, event: AsyncExportAuditEvent) {
        if let Some(hook) = &self.audit {
            hook(event);
        }
    }
}
