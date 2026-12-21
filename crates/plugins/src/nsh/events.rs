//! Native Shell（NSH）薄门面标准脱敏事件类型与发射辅助：仅暴露安全元信息，不泄露签名私钥或原始载荷字节。

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::broadcast;

const BROADCAST_CAPACITY: usize = 128;

/// NSH 发布与吊销事件类别。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NshEventKind {
    PackagePublished,
    AppReleasePublished,
    RevocationPublished,
    AssetUploaded,
    ManifestBuilt,
}

/// NSH 脱敏事件载荷（不含签名私钥、资产字节、完整下载 URL 或吊销密钥 ID 原文）。
#[cfg_attr(
    any(feature = "domain-events", feature = "i18n-db"),
    kxed_runtime::event::event(name = "kxed.nsh.release")
)]
#[cfg_attr(
    not(any(feature = "domain-events", feature = "i18n-db")),
    derive(Serialize, Deserialize)
)]
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NshEvent {
    pub kind: NshEventKind,
    pub app_id: String,
    pub channel: Option<String>,
    pub version: Option<String>,
    pub build: Option<u64>,
    pub sha256_prefix: Option<String>,
    pub revocation_sequence: Option<u64>,
    pub revoked_count: Option<usize>,
    pub occurred_at_ms: i64,
}

impl NshEvent {
    fn digest_prefix(sha256: &str) -> String {
        sha256.chars().take(12).collect()
    }

    pub fn package_published(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        sha256: &str,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: NshEventKind::PackagePublished,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            version: Some(version.into()),
            build: Some(build),
            sha256_prefix: Some(Self::digest_prefix(sha256)),
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }

    pub fn app_release_published(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: NshEventKind::AppReleasePublished,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            version: Some(version.into()),
            build: Some(build),
            sha256_prefix: None,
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
            kind: NshEventKind::RevocationPublished,
            app_id: app_id.into(),
            channel: None,
            version: None,
            build: None,
            sha256_prefix: None,
            revocation_sequence: Some(sequence),
            revoked_count: Some(revoked_count),
            occurred_at_ms,
        }
    }

    pub fn asset_uploaded(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        sha256: &str,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: NshEventKind::AssetUploaded,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            version: None,
            build: None,
            sha256_prefix: Some(Self::digest_prefix(sha256)),
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }

    pub fn manifest_built(
        app_id: impl Into<String>,
        channel: impl Into<String>,
        version: impl Into<String>,
        build: u64,
        occurred_at_ms: i64,
    ) -> Self {
        Self {
            kind: NshEventKind::ManifestBuilt,
            app_id: app_id.into(),
            channel: Some(channel.into()),
            version: Some(version.into()),
            build: Some(build),
            sha256_prefix: None,
            revocation_sequence: None,
            revoked_count: None,
            occurred_at_ms,
        }
    }
}

/// 进程内同步事件回调类型。
pub type NshEventListener = Arc<dyn Fn(&NshEvent) + Send + Sync>;

/// NSH 脱敏事件发射器：支持进程内回调、广播订阅以及存在 `EventService` 时的可选发布。
#[derive(Clone)]
pub struct NshEventEmitter {
    broadcast: broadcast::Sender<NshEvent>,
    listeners: Arc<RwLock<Vec<NshEventListener>>>,
    #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
    event_service: Option<Arc<kxed_runtime::event::EventService>>,
}

impl Default for NshEventEmitter {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for NshEventEmitter {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("NshEventEmitter")
            .field("listeners", &self.listeners.read().len())
            .finish()
    }
}

impl NshEventEmitter {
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
    pub fn add_listener(&self, listener: NshEventListener) {
        self.listeners.write().push(listener);
    }

    /// 订阅进程内脱敏事件广播流。
    pub fn subscribe(&self) -> broadcast::Receiver<NshEvent> {
        self.broadcast.subscribe()
    }

    /// 发射脱敏事件到回调、广播订阅者及可选 `EventService`。
    pub fn emit(&self, event: NshEvent) {
        let snapshot: Vec<NshEventListener> = self.listeners.read().clone();
        for listener in &snapshot {
            listener(&event);
        }
        let _ = self.broadcast.send(event.clone());
        #[cfg(any(feature = "domain-events", feature = "i18n-db"))]
        if let Some(service) = &self.event_service {
            if let Err(error) = service.emit(event) {
                tracing::debug!(
                    target: "kxed::nsh",
                    ?error,
                    "failed to publish redacted nsh event to EventService"
                );
            }
        }
    }
}
