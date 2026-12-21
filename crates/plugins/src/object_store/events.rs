//! 对象存储核心操作（上传/删除/复制/重命名）的脱敏事件、路径摘要脱敏器与事件总线。

use crate::object_store::ObjectStoreError;
use kxed_core::debug_trace::redact::is_sensitive_key;
use object_store::path::Path;
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use tokio::sync::broadcast;

#[cfg(any(feature = "domain-events", feature = "i18n-db"))]
use std::sync::{PoisonError, RwLock};

/// 进程内对象存储事件广播通道的默认有界容量。
pub const DEFAULT_EVENT_CHANNEL_CAPACITY: usize = 256;

/// 对象存储核心写操作类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ObjectStoreOperation {
    Put,
    Delete,
    Copy,
    Rename,
}

impl ObjectStoreOperation {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Put => "put",
            Self::Delete => "delete",
            Self::Copy => "copy",
            Self::Rename => "rename",
        }
    }
}

/// 对象存储核心操作脱敏事件；仅记录后端、桶/磁盘名、脱敏路径摘要、字节数与结果，严禁泄露预签名 URL 或凭据。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.object_store.operation")
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ObjectStoreEvent {
    pub backend: String,
    pub bucket: String,
    pub operation: ObjectStoreOperation,
    pub path_summary: String,
    pub destination_summary: Option<String>,
    pub bytes: Option<u64>,
    pub outcome: String,
    pub duration_ms: i64,
    pub occurred_at_ms: i64,
}

struct ObjectStoreEventBusInner {
    sender: broadcast::Sender<ObjectStoreEvent>,
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    runtime_events: RwLock<Option<Arc<kxed_runtime::event::EventService>>>,
}

/// 对象存储脱敏事件广播总线；未接入 `EventPlugin` 时仍正常向进程内订阅方推送。
#[derive(Clone)]
pub struct ObjectStoreEventBus {
    inner: Arc<ObjectStoreEventBusInner>,
}

impl Default for ObjectStoreEventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for ObjectStoreEventBus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ObjectStoreEventBus")
            .field("receiver_count", &self.inner.sender.receiver_count())
            .finish_non_exhaustive()
    }
}

impl ObjectStoreEventBus {
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_EVENT_CHANNEL_CAPACITY)
    }

    pub fn with_capacity(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity.max(1));
        Self {
            inner: Arc::new(ObjectStoreEventBusInner {
                sender,
                #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
                runtime_events: RwLock::new(None),
            }),
        }
    }

    /// 订阅进程内对象存储核心操作脱敏事件流。
    pub fn subscribe(&self) -> broadcast::Receiver<ObjectStoreEvent> {
        self.inner.sender.subscribe()
    }

    /// 当前活跃的进程内订阅者数量。
    pub fn subscriber_count(&self) -> usize {
        self.inner.sender.receiver_count()
    }

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    pub(crate) fn bind_event_service(&self, service: Arc<kxed_runtime::event::EventService>) {
        *self
            .inner
            .runtime_events
            .write()
            .unwrap_or_else(PoisonError::into_inner) = Some(service);
    }

    pub(crate) fn publish(&self, event: ObjectStoreEvent) {
        let _ = self.inner.sender.send(event.clone());
        self.emit_runtime(event);
    }

    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    fn emit_runtime(&self, event: ObjectStoreEvent) {
        let service = self
            .inner
            .runtime_events
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let Some(service) = service else {
            return;
        };
        if let Err(reason) = service.emit(event) {
            tracing::warn!(
                target: "kxed::object_store",
                reason = ?reason,
                "object store event was not delivered to EventService"
            );
        }
    }

    #[cfg(not(any(feature = "domain-events", feature = "i18n-db")))]
    fn emit_runtime(&self, _event: ObjectStoreEvent) {}
}

/// 将对象路径脱敏为有界摘要：仅保留非敏感顶级前缀、段数、安全扩展名与短哈希，不泄露文件名、敏感段或查询串。
pub fn redact_path_summary(path: &Path) -> String {
    let raw = path.as_ref().split('?').next().unwrap_or("");
    if raw.is_empty() {
        return String::new();
    }
    let segments: Vec<&str> = raw.split('/').filter(|part| !part.is_empty()).collect();
    if segments.is_empty() {
        return String::new();
    }
    let mut hasher = DefaultHasher::new();
    raw.hash(&mut hasher);
    let digest = format!("{:08x}", (hasher.finish() & 0xffff_ffff) as u32);
    let ext = safe_extension(segments.last().copied().unwrap_or(""));
    let count = segments.len();
    if count == 1 {
        return format!("*(1)#{digest}{ext}");
    }
    let first = segments[0];
    let prefix = if is_sensitive_key(first) || first.len() > 32 {
        "[REDACTED]"
    } else {
        first
    };
    format!("{prefix}/*({count})#{digest}{ext}")
}

fn safe_extension(filename: &str) -> String {
    let Some((_, ext)) = filename.rsplit_once('.') else {
        return String::new();
    };
    if !ext.is_empty() && ext.len() <= 12 && ext.bytes().all(|b| b.is_ascii_alphanumeric()) {
        format!(".{}", ext.to_ascii_lowercase())
    } else {
        String::new()
    }
}

pub(crate) fn error_outcome(error: &ObjectStoreError) -> &'static str {
    match error {
        ObjectStoreError::ReadOnly => "read_only",
        ObjectStoreError::TimedOut => "timed_out",
        ObjectStoreError::Busy => "busy",
        ObjectStoreError::CommitUnknown => "outcome_unknown",
        ObjectStoreError::Mirror { .. } => "mirror_failed",
        ObjectStoreError::Unsigned => "unsigned",
        ObjectStoreError::InvalidImage => "invalid_image",
        ObjectStoreError::Store(object_store::Error::NotFound { .. }) => "not_found",
        ObjectStoreError::Store(object_store::Error::AlreadyExists { .. }) => "already_exists",
        ObjectStoreError::Store(object_store::Error::Precondition { .. }) => "precondition",
        ObjectStoreError::Store(_) => "error",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_store::ObjectStoreClient;
    use bytes::Bytes;

    #[test]
    fn path_summary_redacts_sensitive_segments_and_filenames() {
        let normal = Path::from("avatars/user-991/secret_photo.PNG");
        let summary = redact_path_summary(&normal);
        assert!(summary.starts_with("avatars/*(3)#"), "{summary}");
        assert!(summary.ends_with(".png"), "{summary}");
        assert!(!summary.contains("user-991"), "{summary}");
        assert!(!summary.contains("secret_photo"), "{summary}");

        let sensitive = Path::from("access_token/private_doc.pdf");
        let redacted = redact_path_summary(&sensitive);
        assert!(redacted.starts_with("[REDACTED]/*(2)#"), "{redacted}");
        assert!(!redacted.contains("access_token"), "{redacted}");
        assert!(!redacted.contains("private_doc"), "{redacted}");
    }

    #[tokio::test]
    async fn client_emits_redacted_events_for_put_copy_rename_and_delete() {
        let client = ObjectStoreClient::memory();
        let mut rx = client.subscribe();
        let src = Path::from("uploads/secret_user_42/contract.pdf");
        let copied = Path::from("archive/secret_user_42/contract_copy.pdf");
        let moved = Path::from("archive/secret_user_42/contract_moved.pdf");

        client
            .put(&src, Bytes::from_static(b"hello"))
            .await
            .unwrap();
        client.copy(&src, &copied).await.unwrap();
        client.rename(&copied, &moved).await.unwrap();
        client.delete(&moved).await.unwrap();

        let put_evt = rx.recv().await.expect("put event");
        let json = serde_json::to_string(&put_evt).unwrap();
        assert!(!json.contains("secret_user_42"), "{json}");
        assert!(!json.contains("contract.pdf"), "{json}");
        assert_eq!(put_evt.backend, "memory");
        assert_eq!(put_evt.bucket, "memory");
        assert_eq!(put_evt.operation, ObjectStoreOperation::Put);
        assert_eq!(put_evt.bytes, Some(5));
        assert_eq!(put_evt.outcome, "ok");

        let copy_evt = rx.recv().await.expect("copy event");
        assert_eq!(copy_evt.operation, ObjectStoreOperation::Copy);
        assert!(copy_evt.destination_summary.is_some());

        let rename_evt = rx.recv().await.expect("rename event");
        assert_eq!(rename_evt.operation, ObjectStoreOperation::Rename);
        assert!(rename_evt.destination_summary.is_some());

        let del_evt = rx.recv().await.expect("delete event");
        assert_eq!(del_evt.operation, ObjectStoreOperation::Delete);
        assert_eq!(del_evt.outcome, "ok");
    }
}
