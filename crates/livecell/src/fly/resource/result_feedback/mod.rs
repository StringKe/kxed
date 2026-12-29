//! 绑定当前操作者与本次命令结果的页面级反馈存储（Take-Once + 短 TTL 过期）。
//! 业务在 `create`、`update`、`delete`、`restore`、`run_action`、`mount_form` 或 `on_form_change`
//! 中写入 `Alert` 后，由当前页或跳转后的目标页按同一 `Viewer` 原子取出并持久展示，直到关闭或下一次写操作。

mod render;
#[cfg(test)]
mod tests;

pub use crate::sdui::actions::{ActionDiagnostic, DiagnosticHealth};
pub(crate) use render::PageFeedback;

use crate::live::ViewerSession;
use crate::sdui::{Alert, Viewer};
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// 页面级操作结果提示未读取时的默认存活时间；超时后自动清理。
pub const DEFAULT_FEEDBACK_TTL: Duration = Duration::from_secs(60);

/// 单个 `ResourceFeedbackStore` 最多保留的待读取提示条目数，防止异常写入导致内存无限增长。
pub const MAX_PENDING_FEEDBACKS: usize = 1024;

/// Fly Resource 页面关闭当前操作结果提示的内置动作名。
pub const ACTION_DISMISS_FEEDBACK: &str = "$resource.dismiss_feedback";

/// 绑定到当前操作者身份、会话与本次命令结果的隔离键。
/// 必须至少具备已绑定的登录会话或当前命令/挂载分配的一次性结果编号，禁止写入无隔离键的共享条目。
#[derive(Clone, PartialEq, Eq, Hash)]
struct FeedbackViewerKey {
    guard: Option<Arc<str>>,
    subject: Option<Arc<str>>,
    session: Option<ViewerSession>,
    result: Option<Arc<str>>,
    tenant: Option<Arc<str>>,
    impersonator: Option<Arc<str>>,
}

impl FeedbackViewerKey {
    fn from_viewer(viewer: &Viewer) -> Option<Self> {
        let session = viewer.reveal_session();
        let result = viewer.pending_result();
        if session.is_none() && result.is_none() {
            return None;
        }
        let subject = viewer
            .subject()
            .filter(|value| !value.is_empty())
            .map(Arc::from);
        Some(Self {
            guard: viewer.guard().map(Arc::from),
            subject,
            session,
            result,
            tenant: viewer.tenant().map(Arc::from),
            impersonator: viewer.impersonator().map(Arc::from),
        })
    }
}

impl fmt::Debug for FeedbackViewerKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("FeedbackViewerKey")
            .field("guard", &self.guard)
            .field("subject", &self.subject)
            .field("auth_session", &self.session.as_ref().map(|_| "[REDACTED]"))
            .field("has_result", &self.result.is_some())
            .field("tenant", &self.tenant)
            .field("impersonator", &self.impersonator)
            .finish()
    }
}

pub(crate) struct FeedbackEntry {
    pub(crate) id: u64,
    pub(crate) alert: Alert,
}

struct StoredFeedback {
    entry: FeedbackEntry,
    expires_at: Instant,
}

/// 进程内按操作者会话与本次操作结果隔离的页面级反馈存储（Take-Once + TTL 自动过期）。
/// 克隆共享底层存储以便跨 `Panel::resource` 页面实例传递；直接作为字段嵌入 `ResourceContract`
/// 并在 `feedback(&self)` 返回其引用即可。
#[derive(Clone)]
pub struct ResourceFeedbackStore {
    ttl: Duration,
    next_id: Arc<AtomicU64>,
    entries: Arc<Mutex<HashMap<FeedbackViewerKey, StoredFeedback>>>,
}

impl Default for ResourceFeedbackStore {
    fn default() -> Self {
        Self::new()
    }
}

impl ResourceFeedbackStore {
    /// 使用默认 60 秒 TTL 构造存储。
    pub fn new() -> Self {
        Self::with_ttl(DEFAULT_FEEDBACK_TTL)
    }

    /// 使用自定义 TTL 构造存储；零时长会被收敛为至少 1 毫秒，避免所有写入立刻失效。
    pub fn with_ttl(ttl: Duration) -> Self {
        let ttl = if ttl.is_zero() {
            Duration::from_millis(1)
        } else {
            ttl
        };
        Self {
            ttl,
            next_id: Arc::new(AtomicU64::new(1)),
            entries: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn ttl(&self) -> Duration {
        self.ttl
    }

    /// 为当前操作者与本次命令写入待展示的 `Alert`；同一操作内重复调用会覆盖前一条。
    /// 当 `viewer` 既无登录会话又无命令/挂载结果作用域时返回 `false`，避免跨会话串扰。
    pub fn set(&self, viewer: &Viewer, alert: Alert) -> bool {
        self.set_at(viewer, alert, Instant::now())
    }

    /// 为当前操作者与本次命令写入结构化探活/诊断反馈，统一转换为常驻 `Alert` 展示。
    pub fn set_diagnostic(&self, viewer: &Viewer, diagnostic: &ActionDiagnostic) -> bool {
        self.set(viewer, diagnostic.to_alert())
    }

    /// 原子取出并销毁当前操作者对应的待展示 `Alert`。已过期、已读取或身份/会话/操作不匹配时返回 `None`。
    pub fn take(&self, viewer: &Viewer) -> Option<Alert> {
        self.take_entry(viewer).map(|entry| entry.alert)
    }

    /// 主动清除当前操作者下尚未读取的待展示 `Alert`。
    pub fn clear(&self, viewer: &Viewer) {
        if let Some(key) = FeedbackViewerKey::from_viewer(viewer) {
            let mut entries = self.lock();
            entries.remove(&key);
        }
    }

    /// 清理过期条目后返回当前待读取条目数量。
    pub fn len(&self) -> usize {
        self.len_at(Instant::now())
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn has_pending(&self, viewer: &Viewer) -> bool {
        let Some(key) = FeedbackViewerKey::from_viewer(viewer) else {
            return false;
        };
        let mut entries = self.lock();
        prune_expired(&mut entries, Instant::now());
        entries.contains_key(&key)
    }

    pub(crate) fn take_entry(&self, viewer: &Viewer) -> Option<FeedbackEntry> {
        self.take_entry_at(viewer, Instant::now())
    }

    pub(crate) fn set_at(&self, viewer: &Viewer, alert: Alert, now: Instant) -> bool {
        if !viewer.prepare_result() {
            return false;
        }
        let Some(key) = FeedbackViewerKey::from_viewer(viewer) else {
            return false;
        };
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        if entries.len() >= MAX_PENDING_FEEDBACKS
            && !entries.contains_key(&key)
            && let Some(oldest_key) = entries
                .iter()
                .min_by_key(|(_, stored)| stored.expires_at)
                .map(|(candidate, _)| candidate.clone())
        {
            entries.remove(&oldest_key);
        }
        entries.insert(
            key,
            StoredFeedback {
                entry: FeedbackEntry { id, alert },
                expires_at: now + self.ttl,
            },
        );
        true
    }

    pub(crate) fn take_entry_at(&self, viewer: &Viewer, now: Instant) -> Option<FeedbackEntry> {
        let key = FeedbackViewerKey::from_viewer(viewer)?;
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        entries.remove(&key).map(|stored| stored.entry)
    }

    pub(crate) fn len_at(&self, now: Instant) -> usize {
        let mut entries = self.lock();
        prune_expired(&mut entries, now);
        entries.len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<FeedbackViewerKey, StoredFeedback>> {
        self.entries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl fmt::Debug for ResourceFeedbackStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ResourceFeedbackStore")
            .field("ttl", &self.ttl)
            .field("pending", &self.len())
            .finish()
    }
}

fn prune_expired(entries: &mut HashMap<FeedbackViewerKey, StoredFeedback>, now: Instant) {
    entries.retain(|_, stored| stored.expires_at > now);
}
