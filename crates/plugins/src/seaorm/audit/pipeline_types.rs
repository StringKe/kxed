use crate::seaorm::audit::history::LogLine;
use kxed_core::audit::Actor;
use serde_json::Value;
use std::fmt;
use std::time::Duration;

pub const DEFAULT_AUDIT_PIPELINE_CAPACITY: usize = 4096;
/// 默认单批落库条数（匹配 `write_logs_to` 的 64 行多行 `INSERT` 分块上限）。
pub const DEFAULT_AUDIT_PIPELINE_BATCH_SIZE: usize = 64;
pub const DEFAULT_AUDIT_PIPELINE_FLUSH_INTERVAL: Duration = Duration::from_millis(50);

/// [`crate::seaorm::audit::AuditPipeline`] 的单条审计记录。
#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub kind: String,
    pub subject: String,
    pub subject_id: String,
    pub tenant_id: String,
    pub action: String,
    pub changes: Value,
    pub actor: Actor,
}

impl AuditRecord {
    pub fn new(
        kind: impl Into<String>,
        subject: impl Into<String>,
        subject_id: impl Into<String>,
        action: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            subject: subject.into(),
            subject_id: subject_id.into(),
            tenant_id: String::new(),
            action: action.into(),
            changes: Value::Object(serde_json::Map::new()),
            actor: Actor::system(),
        }
    }

    #[must_use]
    pub fn with_tenant_id(mut self, tenant_id: impl Into<String>) -> Self {
        self.tenant_id = tenant_id.into();
        self
    }

    #[must_use]
    pub fn with_changes(mut self, changes: Value) -> Self {
        self.changes = changes;
        self
    }

    #[must_use]
    pub fn with_actor(mut self, actor: Actor) -> Self {
        self.actor = actor;
        self
    }

    pub(crate) fn as_log_line(&self) -> LogLine<'_> {
        LogLine {
            kind: &self.kind,
            subject: &self.subject,
            subject_id: &self.subject_id,
            tenant_id: &self.tenant_id,
            action: &self.action,
            changes: self.changes.clone(),
            actor: &self.actor,
        }
    }
}

/// [`crate::seaorm::audit::AuditPipeline`] 运行参数配置。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuditPipelineConfig {
    pub capacity: usize,
    pub batch_size: usize,
    pub flush_interval: Duration,
}

impl Default for AuditPipelineConfig {
    fn default() -> Self {
        Self {
            capacity: DEFAULT_AUDIT_PIPELINE_CAPACITY,
            batch_size: DEFAULT_AUDIT_PIPELINE_BATCH_SIZE,
            flush_interval: DEFAULT_AUDIT_PIPELINE_FLUSH_INTERVAL,
        }
    }
}

/// 异步审计管线入队、刷新或停机时的错误。
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditPipelineError {
    QueueFull,
    RuntimeUnavailable,
    WorkerClosed,
}

impl fmt::Display for AuditPipelineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::QueueFull => write!(f, "audit pipeline bounded queue is full"),
            Self::RuntimeUnavailable => {
                write!(f, "audit pipeline called outside an active Tokio runtime")
            }
            Self::WorkerClosed => write!(f, "audit pipeline worker exited before flush completed"),
        }
    }
}

impl std::error::Error for AuditPipelineError {}
