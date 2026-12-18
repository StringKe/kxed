//! OTA 状态机数据结构、槽位记录与跨平台清理/下载接口契约。

use super::crypto::OtaError;
use super::manifest::{BundleManifest, PackManifest};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

pub(crate) const DEFAULT_CONFIRM_TIMEOUT: Duration = Duration::from_secs(10);
pub(crate) const DEFAULT_PACK_QUOTA_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub const fn other(self) -> Self {
        match self {
            Self::A => Self::B,
            Self::B => Self::A,
        }
    }

    pub const fn dir_name(self) -> &'static str {
        match self {
            Self::A => "slot-a",
            Self::B => "slot-b",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OtaStatus {
    Idle,
    Checking,
    RevocationCheck,
    RuntimeUpdateRequired,
    DownloadingBundle,
    StagedSlot,
    PendingConfirm,
    Healthy,
    Rollback,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotRecord {
    pub build: u64,
    pub version: String,
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<String>,
    pub confirmed: bool,
    pub files: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackRecord {
    pub manifest: PackManifest,
    pub files: BTreeMap<String, String>,
    pub last_used_ms: i64,
    pub pinned: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OtaState {
    pub active_slot: Option<Slot>,
    pub staged_slot: Option<Slot>,
    pub pending_slot: Option<Slot>,
    pub pending_since_ms: Option<i64>,
    pub last_healthy_slot: Option<Slot>,
    pub slot_a: Option<SlotRecord>,
    pub slot_b: Option<SlotRecord>,
    pub bad_builds: BTreeSet<u64>,
    pub bad_shas: BTreeSet<String>,
    /// 最近一次验签通过的吊销表序号；`None`（含状态文件里没有这个字段）表示从未见过吊销表。
    /// 见过之后吊销表再缺失即拒绝，防止剥离吊销表让已吊销的包复活。旧版本写入的 `last_revocation_seq`
    /// 没有经过验签，换字段名让它被忽略，否则服务端未发布吊销表时更新会一直被拒绝。
    pub verified_revocation_seq: Option<u64>,
    pub packs: BTreeMap<String, PackRecord>,
}

impl OtaState {
    pub fn slot(&self, slot: Slot) -> Option<&SlotRecord> {
        match slot {
            Slot::A => self.slot_a.as_ref(),
            Slot::B => self.slot_b.as_ref(),
        }
    }

    pub fn slot_mut(&mut self, slot: Slot) -> &mut Option<SlotRecord> {
        match slot {
            Slot::A => &mut self.slot_a,
            Slot::B => &mut self.slot_b,
        }
    }
}

/// 切槽时清理当前 Origin HTTP 缓存的策略声明：严禁清理 Cookie、LocalStorage、IndexedDB 与钥匙串。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OriginCachePolicy {
    pub clear_http_disk_cache: bool,
    pub preserve_cookies: bool,
    pub preserve_local_storage: bool,
    pub preserve_indexed_db: bool,
    pub preserve_keychain: bool,
}

impl Default for OriginCachePolicy {
    fn default() -> Self {
        Self {
            clear_http_disk_cache: true,
            preserve_cookies: true,
            preserve_local_storage: true,
            preserve_indexed_db: true,
            preserve_keychain: true,
        }
    }
}

pub trait OriginCacheClearer: Send + Sync {
    fn policy(&self) -> OriginCachePolicy {
        OriginCachePolicy::default()
    }

    fn clear_origin_http_cache(&self, origin: &str) -> Result<(), OtaError>;
}

pub trait BundleFetcher: Send + Sync {
    fn fetch_bytes<'a>(
        &'a self,
        url: &'a str,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<u8>, OtaError>> + Send + 'a>>;
}

#[derive(Clone, Debug)]
pub struct OtaConfig {
    pub app_id: String,
    pub channel: String,
    pub runtime_version: String,
    pub public_key_base64: String,
    pub origin: String,
    pub confirm_timeout: Duration,
    pub pack_quota_bytes: u64,
    pub csp: String,
}

impl OtaConfig {
    pub fn new(
        app_id: impl Into<String>,
        runtime_version: impl Into<String>,
        public_key_base64: impl Into<String>,
    ) -> Self {
        Self {
            app_id: app_id.into(),
            channel: "stable".to_owned(),
            runtime_version: runtime_version.into(),
            public_key_base64: public_key_base64.into(),
            origin: "kxed-app://localhost".to_owned(),
            confirm_timeout: DEFAULT_CONFIRM_TIMEOUT,
            pack_quota_bytes: DEFAULT_PACK_QUOTA_BYTES,
            csp: "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; connect-src 'self' ipc: http://ipc.localhost https:".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedAsset {
    pub bytes: Vec<u8>,
    pub content_type: &'static str,
    pub cache_control: &'static str,
    pub etag: String,
    pub csp: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateOutcome {
    UpToDate,
    Staged {
        slot: Slot,
        build: u64,
    },
    RuntimeUpdateRequired {
        required: String,
        manifest: BundleManifest,
    },
    RolledBackRevoked {
        fallback_slot: Option<Slot>,
    },
    Rejected {
        reason: String,
    },
}
