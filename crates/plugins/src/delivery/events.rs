//! 交付控制面标准脱敏事件类型与发射辅助：仅暴露安全元信息，不泄露私钥、原始载荷字节或吊销密钥清单原文。

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

const BROADCAST_CAPACITY: usize = 128;

/// 交付控制面核心变更事件类别。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryEventKind {
    BundlePublished,
    RuntimePublished,
    PackPublished,
    RevocationPublished,
    AssetUploaded,
}

/// 交付控制面脱敏事件载荷（不含签名私钥、资产字节、完整下载 URL 或原始吊销密钥 ID）。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.delivery.release")
)]
#[cfg_attr(
    not(any(feature = "domain-events", feature = "i18n-db")),
    derive(Serialize, Deserialize)
)]
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryEvent {
    pub kind: DeliveryEventKind,
    pub app_id: String,
    pub channel: Option<String>,
    pub pack_id: Option<String>,
    pub version: Option<String>,
    pub build: Option<u64>,
    pub sha256_prefix: Option<String>,
    pub size_bytes: Option<u64>,
    pub revocation_sequence: Option<u64>,
    pub revoked_count: Option<usize>,
    pub occurred_at_ms: i64,
}

impl DeliveryEvent {
    /// 截取摘要前 12 位十六进制字符作为安全指纹。
    pub fn digest_prefix(sha256: &str) -> String {
        sha256.chars().take(12).collect()
    }

    pub fn bundle_published(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        sha256: &str,
        size_bytes: u64,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: DeliveryEventKind::BundlePublished,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            pack_id: None,
            version: Some(version.into()),
            build: Some(build),
            sha256_prefix: Some(Self::digest_prefix(sha256)),
            size_bytes: Some(size_bytes),
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }

    pub fn runtime_published(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: DeliveryEventKind::RuntimePublished,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            pack_id: None,
            version: Some(version.into()),
            build: Some(build),
            sha256_prefix: None,
            size_bytes: None,
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }

    #[expect(clippy::too_many_arguments)]
    pub fn pack_published(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        pack_id: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        sha256: &str,
        size_bytes: u64,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: DeliveryEventKind::PackPublished,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            pack_id: Some(pack_id.into()),
            version: Some(version.into()),
            build: Some(build),
            sha256_prefix: Some(Self::digest_prefix(sha256)),
            size_bytes: Some(size_bytes),
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }

    pub fn revocation_published(
        app_id: impl Into<String>,
        sequence: u64,
        revoked_count: usize,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: DeliveryEventKind::RevocationPublished,
            app_id: app_id.into(),
            channel: None,
            pack_id: None,
            version: None,
            build: None,
            sha256_prefix: None,
            size_bytes: None,
            revocation_sequence: Some(sequence),
            revoked_count: Some(revoked_count),
            occurred_at_ms,
        }
    }

    pub fn asset_uploaded(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        sha256: &str,
        size_bytes: u64,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: DeliveryEventKind::AssetUploaded,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            pack_id: None,
            version: None,
            build: None,
            sha256_prefix: Some(Self::digest_prefix(sha256)),
            size_bytes: Some(size_bytes),
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }
}

/// 进程内同步事件回调类型。
pub type DeliveryEventListener = Arc<dyn Fn(&DeliveryEvent) + Send + Sync>;

/// 交付控制面脱敏事件发射器：支持进程内回调、广播订阅以及存在 `EventService` 时的可选发布。
#[derive(Clone)]
pub struct DeliveryEventEmitter {
    broadcast: broadcast::Sender<DeliveryEvent>,
    listeners: Arc<RwLock<Vec<DeliveryEventListener>>>,
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    event_service: Option<Arc<kxed_runtime::event::EventService>>,
}

impl Default for DeliveryEventEmitter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for DeliveryEventEmitter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeliveryEventEmitter")
            .field("listeners", &self.listeners.read().len())
            .finish()
    }
}

impl DeliveryEventEmitter {
    pub fn new() -> Self {
        let (broadcast, _) = broadcast::channel(BROADCAST_CAPACITY);
        Self {
            broadcast,
            listeners: Arc::new(RwLock::new(Vec::new())),
            #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
            event_service: None,
        }
    }

    /// 绑定可选 `EventService`，存在时将脱敏事件同步发往事件总线。
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    #[must_use]
    pub fn with_event_service(
        mut self,
        service: Option<Arc<kxed_runtime::event::EventService>>,
    ) -> Self {
        self.event_service = service;
        self
    }

    /// 登记进程内脱敏事件回调钩子。
    pub fn add_listener(&self, listener: DeliveryEventListener) {
        self.listeners.write().push(listener);
    }

    /// 订阅进程内脱敏事件广播流。
    pub fn subscribe(&self) -> broadcast::Receiver<DeliveryEvent> {
        self.broadcast.subscribe()
    }

    /// 发射脱敏事件到回调、广播订阅者及可选 `EventService`。
    pub fn emit(&self, event: DeliveryEvent) {
        let snapshot: Vec<DeliveryEventListener> = self.listeners.read().clone();
        for listener in &snapshot {
            listener(&event);
        }
        let _ = self.broadcast.send(event.clone());
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        if let Some(service) = &self.event_service {
            if let Err(error) = service.emit(event) {
                tracing::debug!(
                    target: "kxed::delivery",
                    ?error,
                    "failed to publish redacted delivery event to EventService"
                );
            }
        }
    }
}
