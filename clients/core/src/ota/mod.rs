//! 通用 A/B 槽 + CAS 热更新状态机、`packs/<pack-id>` 分包与 LRU GC、Origin HTTP 缓存清理与底座补丁消费。

pub mod cas;
pub mod crypto;
pub mod manifest;
pub mod packs;
pub mod resolve;
pub mod types;
pub mod updater;

pub use cas::{CasPool, GcReport};
pub use crypto::{
    compare_semver, normalize_rel_path, sha256_hex, verify_ed25519_signature, OtaError,
};
pub use manifest::{
    AppliedRevocations, AssetEntry, AssetManifest, BundleManifest, BundlePackage, PackManifest,
    PatchAsset, PlatformAsset, RevocationList, RuntimeUpdateProjection, SignedRevocations,
    TauriPlatformProjection,
};
pub use types::{
    BundleFetcher, OriginCacheClearer, OriginCachePolicy, OtaConfig, OtaState, OtaStatus,
    PackRecord, ResolvedAsset, Slot, SlotRecord, UpdateOutcome,
};

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const STATE_FILE: &str = "ota-state.json";

pub struct OtaManager {
    pub(crate) root: PathBuf,
    pub(crate) cas: CasPool,
    pub(crate) config: OtaConfig,
    pub(crate) state: Mutex<OtaState>,
    pub(crate) status: Mutex<OtaStatus>,
    pub(crate) builtin: Mutex<BTreeMap<String, Vec<u8>>>,
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl OtaManager {
    pub fn open(root: impl AsRef<Path>, config: OtaConfig) -> Result<Self, OtaError> {
        let root = root.as_ref().to_path_buf();
        fs::create_dir_all(&root)?;
        fs::create_dir_all(root.join(Slot::A.dir_name()))?;
        fs::create_dir_all(root.join(Slot::B.dir_name()))?;
        fs::create_dir_all(root.join("packs"))?;
        let cas = CasPool::open(&root)?;
        let state_path = root.join(STATE_FILE);
        let state = if state_path.is_file() {
            let bytes = fs::read(&state_path)?;
            serde_json::from_slice(&bytes)
                .map_err(|err| OtaError::InvalidInput(format!("corrupt ota-state.json: {err}")))?
        } else {
            OtaState::default()
        };
        Ok(Self {
            root,
            cas,
            config,
            state: Mutex::new(state),
            status: Mutex::new(OtaStatus::Idle),
            builtin: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn cas(&self) -> &CasPool {
        &self.cas
    }

    pub fn status(&self) -> OtaStatus {
        *self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn state(&self) -> OtaState {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn set_builtin_fallback(&self, files: BTreeMap<String, Vec<u8>>) -> Result<(), OtaError> {
        let mut normalized = BTreeMap::new();
        for (k, v) in files {
            let rel = normalize_rel_path(&k)?;
            if rel == "sw.js" {
                continue;
            }
            normalized.insert(rel, v);
        }
        *self
            .builtin
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = normalized;
        Ok(())
    }

    pub(crate) fn save_state(&self, state: &OtaState) -> Result<(), OtaError> {
        let bytes = serde_json::to_vec_pretty(state)
            .map_err(|err| OtaError::InvalidInput(format!("serialize ota state: {err}")))?;
        let tmp = self.root.join(format!(".{STATE_FILE}.tmp"));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, self.root.join(STATE_FILE))?;
        Ok(())
    }

    pub(crate) fn set_status(&self, status: OtaStatus) {
        *self
            .status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }

    /// 冷启自检：若上次切换后未收到 `notify_ready()` 即崩溃或退出，自动回滚至上一健康槽或内置兜底包并拉黑坏包。
    pub fn on_startup(
        &self,
        cache_clearer: Option<&dyn OriginCacheClearer>,
    ) -> Result<Option<u64>, OtaError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(pending) = state.pending_slot {
            let unconfirmed = state.slot(pending).is_some_and(|s| !s.confirmed);
            if unconfirmed {
                let rolled_back_build = Self::perform_rollback(&mut state, pending);
                self.save_state(&state)?;
                drop(state);
                self.set_status(OtaStatus::Rollback);
                if let Some(clearer) = cache_clearer {
                    clearer.clear_origin_http_cache(&self.config.origin)?;
                }
                self.set_status(OtaStatus::Idle);
                return Ok(rolled_back_build);
            }
        }
        Ok(None)
    }

    pub(crate) fn perform_rollback(state: &mut OtaState, bad_slot: Slot) -> Option<u64> {
        let bad_info = state
            .slot(bad_slot)
            .map(|rec| (rec.build, rec.sha256.to_ascii_lowercase()));
        if let Some((build, sha)) = &bad_info {
            state.bad_builds.insert(*build);
            state.bad_shas.insert(sha.clone());
        }
        *state.slot_mut(bad_slot) = None;
        state.pending_slot = None;
        state.pending_since_ms = None;
        state.active_slot = state.last_healthy_slot.filter(|s| *s != bad_slot);
        bad_info.map(|(build, _)| build)
    }
}

pub fn content_type_for_path(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".html") {
        "text/html; charset=utf-8"
    } else if lower.ends_with(".js") || lower.ends_with(".mjs") {
        "application/javascript; charset=utf-8"
    } else if lower.ends_with(".css") {
        "text/css; charset=utf-8"
    } else if lower.ends_with(".json") || lower.ends_with(".webmanifest") {
        "application/json; charset=utf-8"
    } else if lower.ends_with(".wasm") {
        "application/wasm"
    } else if lower.ends_with(".svg") {
        "image/svg+xml"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else if lower.ends_with(".woff2") {
        "font/woff2"
    } else {
        "application/octet-stream"
    }
}

pub fn is_entry_or_manifest(path: &str) -> bool {
    matches!(
        path,
        "index.html"
            | "manifest.webmanifest"
            | "asset-manifest.json"
            | "latest.json"
            | "revocations.json"
    )
}

pub fn unpack_zip_entries(zip_bytes: &[u8]) -> Result<BTreeMap<String, Vec<u8>>, OtaError> {
    let cursor = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|err| OtaError::InvalidInput(format!("invalid zip bundle: {err}")))?;
    let mut out = BTreeMap::new();
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|err| OtaError::InvalidInput(format!("zip entry error: {err}")))?;
        if file.is_dir() {
            continue;
        }
        let name = file
            .enclosed_name()
            .ok_or_else(|| OtaError::InvalidInput("unsafe zip entry path".to_owned()))?;
        let rel = normalize_rel_path(&name.to_string_lossy())?;
        if rel == "sw.js" || rel.ends_with("/sw.js") {
            return Err(OtaError::ForbiddenAsset(rel));
        }
        let mut buf = Vec::with_capacity(file.size() as usize);
        file.read_to_end(&mut buf)?;
        out.insert(rel, buf);
    }
    Ok(out)
}
