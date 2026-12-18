//! OTA 状态机：Ed25519 + SHA-256 校验、单调 `sequence` 防重放吊销、`min_runtime` 门控、A/B 切槽与超时回滚。

use super::crypto::{compare_semver, sha256_hex, verify_ed25519_signature, OtaError};
use super::manifest::{
    AppliedRevocations, AssetManifest, BundleManifest, BundlePackage, RevocationList,
    SignedRevocations,
};
use super::{
    now_ms, unpack_zip_entries, BundleFetcher, OriginCacheClearer, OtaManager, OtaState, OtaStatus,
    Slot, SlotRecord, UpdateOutcome,
};
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

impl OtaManager {
    /// 验签并应用吊销表。`signed` 为 `None` 表示服务端返回 404（尚未发布）。
    /// 签名、`app_id` 或序号任一不符都拒绝且不改动已记录的序号，伪造的大序号因此无法锁死后续更新。
    pub fn apply_revocations(
        &self,
        signed: Option<SignedRevocations<'_>>,
    ) -> Result<AppliedRevocations, OtaError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(signed) = signed else {
            if state.verified_revocation_seq.is_some() {
                return Err(OtaError::RevocationListMissing);
            }
            return Ok(AppliedRevocations::default());
        };
        let list = signed.verify(&self.config.public_key_base64)?;
        if list.app_id != self.config.app_id {
            return Err(OtaError::RevocationAppMismatch {
                expected: self.config.app_id.clone(),
                actual: list.app_id,
            });
        }
        if let Some(current) = state.verified_revocation_seq {
            if list.sequence < current {
                return Err(OtaError::ReplayedRevocation {
                    incoming: list.sequence,
                    current,
                });
            }
        }
        state.verified_revocation_seq = Some(list.sequence);
        for sha in &list.revoked_packages {
            state.bad_shas.insert(sha.to_ascii_lowercase());
        }
        let mut rolled_back = false;
        if let Some(active) = state.active_slot {
            if let Some(rec) = state.slot(active) {
                if list.is_package_revoked(&rec.sha256, rec.key_id.as_deref()) {
                    Self::perform_rollback(&mut state, active);
                    rolled_back = true;
                }
            }
        }
        // 同时清理被吊销的按需分包，防止子应用或资源继续打开。
        state.packs.retain(|pack_id, rec| {
            !list.is_pack_revoked(
                pack_id,
                &rec.manifest.sha256,
                rec.manifest.release_key_id.as_deref(),
            )
        });
        self.save_state(&state)?;
        Ok(AppliedRevocations {
            list: Some(list),
            rolled_back,
        })
    }

    pub async fn check_and_stage(
        &self,
        manifest_bytes: &[u8],
        sig_base64: &str,
        revocations: Option<SignedRevocations<'_>>,
        fetcher: &dyn BundleFetcher,
    ) -> Result<UpdateOutcome, OtaError> {
        self.set_status(OtaStatus::Checking);
        verify_ed25519_signature(&self.config.public_key_base64, manifest_bytes, sig_base64)?;
        let manifest: BundleManifest = serde_json::from_slice(manifest_bytes)
            .map_err(|err| OtaError::InvalidInput(format!("invalid latest.json: {err}")))?;

        self.set_status(OtaStatus::RevocationCheck);
        let applied = self.apply_revocations(revocations)?;
        if applied.rolled_back {
            self.set_status(OtaStatus::Rollback);
            let fallback_slot = self.state().active_slot;
            self.set_status(OtaStatus::Idle);
            return Ok(UpdateOutcome::RolledBackRevoked { fallback_slot });
        }

        let Some(pkg) = manifest.package.clone() else {
            self.set_status(OtaStatus::Idle);
            return Ok(UpdateOutcome::UpToDate);
        };
        if compare_semver(&self.config.runtime_version, &pkg.min_runtime) == Ordering::Less {
            self.set_status(OtaStatus::RuntimeUpdateRequired);
            return Ok(UpdateOutcome::RuntimeUpdateRequired {
                required: pkg.min_runtime,
                manifest,
            });
        }
        if let Some(reject) = self.preflight_package(&pkg, applied.list.as_ref()) {
            self.set_status(OtaStatus::Idle);
            return Ok(reject);
        }

        self.set_status(OtaStatus::DownloadingBundle);
        let zip_bytes = fetcher.fetch_bytes(&pkg.url).await?;
        let actual_sha = sha256_hex(&zip_bytes);
        if !actual_sha.eq_ignore_ascii_case(&pkg.sha256) {
            self.set_status(OtaStatus::Idle);
            return Err(OtaError::Crypto(format!(
                "bundle sha256 mismatch: expected {}, got {actual_sha}",
                pkg.sha256
            )));
        }
        let entries = unpack_zip_entries(&zip_bytes)?;
        let slot = self.commit_slot_entries(&pkg, &manifest.version, entries)?;
        self.set_status(OtaStatus::StagedSlot);
        Ok(UpdateOutcome::Staged {
            slot,
            build: pkg.build,
        })
    }

    /// 增量 CAS 分发：仅向远端拉取本地 `assets-cas/` 尚未持有的新增或变更文件。
    pub async fn stage_incremental(
        &self,
        pkg: &BundlePackage,
        version: &str,
        asset_manifest: &AssetManifest,
        revocations: Option<SignedRevocations<'_>>,
        fetcher: &dyn BundleFetcher,
        base_asset_url: &str,
    ) -> Result<UpdateOutcome, OtaError> {
        self.set_status(OtaStatus::RevocationCheck);
        let applied = self.apply_revocations(revocations)?;
        if applied.rolled_back {
            let fallback_slot = self.state().active_slot;
            return Ok(UpdateOutcome::RolledBackRevoked { fallback_slot });
        }
        if compare_semver(&self.config.runtime_version, &pkg.min_runtime) == Ordering::Less {
            self.set_status(OtaStatus::RuntimeUpdateRequired);
            return Err(OtaError::RuntimeTooOld {
                current: self.config.runtime_version.clone(),
                required: pkg.min_runtime.clone(),
            });
        }
        if let Some(reject) = self.preflight_package(pkg, applied.list.as_ref()) {
            return Ok(reject);
        }

        self.set_status(OtaStatus::DownloadingBundle);
        let missing = self.cas.missing(&asset_manifest.files);
        let prefix = base_asset_url.trim_end_matches('/');
        for entry in missing {
            if entry.path == "sw.js" || entry.path.ends_with("/sw.js") {
                return Err(OtaError::ForbiddenAsset(entry.path.clone()));
            }
            let url = format!("{prefix}/{}", entry.path);
            let bytes = fetcher.fetch_bytes(&url).await?;
            self.cas.put(&entry.sha256, &bytes)?;
        }
        let mut files = BTreeMap::new();
        for entry in &asset_manifest.files {
            if entry.path == "sw.js" || entry.path.ends_with("/sw.js") {
                return Err(OtaError::ForbiddenAsset(entry.path.clone()));
            }
            files.insert(entry.path.clone(), entry.sha256.to_ascii_lowercase());
        }
        let slot = self.commit_slot_map(pkg, version, files)?;
        self.set_status(OtaStatus::StagedSlot);
        Ok(UpdateOutcome::Staged {
            slot,
            build: pkg.build,
        })
    }

    fn preflight_package(
        &self,
        pkg: &BundlePackage,
        revocations: Option<&RevocationList>,
    ) -> Option<UpdateOutcome> {
        let key_id = pkg.release_key_id.as_deref();
        if revocations.is_some_and(|list| list.is_package_revoked(&pkg.sha256, key_id)) {
            return Some(UpdateOutcome::Rejected {
                reason: "revoked".to_owned(),
            });
        }
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.bad_builds.contains(&pkg.build)
            || state.bad_shas.contains(&pkg.sha256.to_ascii_lowercase())
        {
            return Some(UpdateOutcome::Rejected {
                reason: "blacklisted".to_owned(),
            });
        }
        if let Some(active) = state.active_slot.and_then(|s| state.slot(s)) {
            if pkg.build <= active.build {
                return Some(UpdateOutcome::UpToDate);
            }
        }
        None
    }

    fn commit_slot_entries(
        &self,
        pkg: &BundlePackage,
        version: &str,
        entries: BTreeMap<String, Vec<u8>>,
    ) -> Result<Slot, OtaError> {
        let mut files = BTreeMap::new();
        for (rel, bytes) in entries {
            let digest = sha256_hex(&bytes);
            self.cas.put(&digest, &bytes)?;
            files.insert(rel, digest);
        }
        self.commit_slot_map(pkg, version, files)
    }

    fn commit_slot_map(
        &self,
        pkg: &BundlePackage,
        version: &str,
        files: BTreeMap<String, String>,
    ) -> Result<Slot, OtaError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = state.active_slot.map(Slot::other).unwrap_or(Slot::A);
        *state.slot_mut(target) = Some(SlotRecord {
            build: pkg.build,
            version: version.to_owned(),
            sha256: pkg.sha256.to_ascii_lowercase(),
            key_id: pkg.release_key_id.clone(),
            confirmed: false,
            files,
        });
        state.staged_slot = Some(target);
        self.save_state(&state)?;
        Ok(target)
    }

    /// 原子切换激活槽指针，进入 `PendingConfirm` 等待前端 `notifyReady()`，并仅清理当前 Origin HTTP 缓存。
    pub fn activate_staged(
        &self,
        cache_clearer: Option<&dyn OriginCacheClearer>,
    ) -> Result<Slot, OtaError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = state
            .staged_slot
            .take()
            .ok_or_else(|| OtaError::InvalidInput("no staged slot to activate".to_owned()))?;
        state.active_slot = Some(target);
        state.pending_slot = Some(target);
        state.pending_since_ms = Some(now_ms());
        self.save_state(&state)?;
        drop(state);
        self.set_status(OtaStatus::PendingConfirm);
        if let Some(clearer) = cache_clearer {
            clearer.clear_origin_http_cache(&self.config.origin)?;
        }
        Ok(target)
    }

    pub fn notify_ready(&self) -> Result<(), OtaError> {
        let protected = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(active) = state.active_slot {
                if let Some(rec) = state.slot_mut(active) {
                    rec.confirmed = true;
                }
                state.last_healthy_slot = Some(active);
            }
            state.pending_slot = None;
            state.pending_since_ms = None;
            self.save_state(&state)?;
            Self::protected_shas(&state)
        };
        self.set_status(OtaStatus::Healthy);
        let _ = self.cas.gc_orphans(&protected)?;
        self.set_status(OtaStatus::Idle);
        Ok(())
    }

    /// 超过确认窗口未收到 `notifyReady()` 时自动回滚至上一健康槽并拉黑坏包。
    pub fn check_confirm_timeout(
        &self,
        current_ms: i64,
        cache_clearer: Option<&dyn OriginCacheClearer>,
    ) -> Result<Option<u64>, OtaError> {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let (Some(pending), Some(since)) = (state.pending_slot, state.pending_since_ms) else {
            return Ok(None);
        };
        if current_ms.saturating_sub(since) <= self.config.confirm_timeout.as_millis() as i64 {
            return Ok(None);
        }
        let bad_build = Self::perform_rollback(&mut state, pending);
        self.save_state(&state)?;
        drop(state);
        self.set_status(OtaStatus::Rollback);
        if let Some(clearer) = cache_clearer {
            clearer.clear_origin_http_cache(&self.config.origin)?;
        }
        self.set_status(OtaStatus::Idle);
        Ok(bad_build)
    }

    pub(crate) fn protected_shas(state: &OtaState) -> BTreeSet<String> {
        let mut shas = BTreeSet::new();
        for slot in [
            state.active_slot,
            state.last_healthy_slot,
            state.staged_slot,
        ]
        .into_iter()
        .flatten()
        {
            if let Some(rec) = state.slot(slot) {
                shas.extend(rec.files.values().cloned());
            }
        }
        for pack in state.packs.values() {
            shas.extend(pack.files.values().cloned());
        }
        shas
    }
}
