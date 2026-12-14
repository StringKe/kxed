//! 通用按需分包（`packs/<pack-id>`）加载、ACL 清单校验、`min_shell_build` 门控与 LRU 配额 GC。

use super::crypto::{sha256_hex, validate_segment, OtaError};
use super::manifest::{PackManifest, RevocationList};
use super::{
    content_type_for_path, now_ms, unpack_zip_entries, OtaManager, PackRecord, ResolvedAsset,
};
use std::collections::BTreeMap;

impl OtaManager {
    pub fn install_pack_zip(
        &self,
        manifest: PackManifest,
        zip_bytes: &[u8],
        revocations: &RevocationList,
        pinned: bool,
    ) -> Result<(), OtaError> {
        validate_segment(&manifest.id, "pack_id", 128)?;
        if revocations.is_pack_revoked(&manifest.id, &manifest.sha256) {
            return Err(OtaError::Revoked(manifest.id));
        }
        let actual_sha = sha256_hex(zip_bytes);
        if !actual_sha.eq_ignore_ascii_case(&manifest.sha256) {
            return Err(OtaError::Crypto(format!(
                "pack {} sha256 mismatch: expected {}, got {actual_sha}",
                manifest.id, manifest.sha256
            )));
        }
        let current_shell = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state
                .active_slot
                .and_then(|s| state.slot(s).map(|rec| rec.build))
                .unwrap_or(0)
        };
        if current_shell < manifest.min_shell_build {
            return Err(OtaError::ShellTooOld {
                current: current_shell,
                required: manifest.min_shell_build,
            });
        }
        let entries = unpack_zip_entries(zip_bytes)?;
        let mut files = BTreeMap::new();
        for (rel, bytes) in entries {
            let digest = sha256_hex(&bytes);
            self.cas.put(&digest, &bytes)?;
            files.insert(rel, digest);
        }
        {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.packs.insert(
                manifest.id.clone(),
                PackRecord {
                    manifest,
                    files,
                    last_used_ms: now_ms(),
                    pinned,
                },
            );
            self.save_state(&state)?;
        }
        let _ = self.gc_packs_to_quota()?;
        Ok(())
    }

    pub fn resolve_pack_asset(
        &self,
        pack_id: &str,
        raw_path: &str,
    ) -> Result<Option<ResolvedAsset>, OtaError> {
        validate_segment(pack_id, "pack_id", 128)?;
        let rel = super::crypto::normalize_rel_path(raw_path)?;
        let lookup = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let Some(pack) = state.packs.get_mut(pack_id) else {
                return Ok(None);
            };
            let now = now_ms();
            let should_persist = now.saturating_sub(pack.last_used_ms) >= 5_000;
            pack.last_used_ms = now;
            let sha = pack
                .files
                .get(&rel)
                .or_else(|| pack.manifest.entry.as_ref().and_then(|e| pack.files.get(e)))
                .cloned();
            let ver = pack.manifest.version.clone();
            let connect = if pack.manifest.connect_src.is_empty() {
                "'none'".to_owned()
            } else {
                pack.manifest.connect_src.join(" ")
            };
            let csp = format!(
                "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; connect-src {connect}"
            );
            if should_persist {
                self.save_state(&state)?;
            }
            sha.map(|s| (s, ver, csp))
        };
        let Some((sha, ver, csp)) = lookup else {
            return Ok(None);
        };
        let Some(bytes) = self.cas.get(&sha)? else {
            return Ok(None);
        };
        Ok(Some(ResolvedAsset {
            bytes,
            content_type: content_type_for_path(&rel),
            cache_control: "no-store",
            etag: format!("\"pack-{pack_id}-{ver}\""),
            csp,
        }))
    }

    pub fn unload_pack(&self, pack_id: &str) -> Result<bool, OtaError> {
        let protected = {
            let mut state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let removed = state.packs.remove(pack_id).is_some();
            if removed {
                self.save_state(&state)?;
            }
            if !removed {
                return Ok(false);
            }
            Self::protected_shas(&state)
        };
        let _ = self.cas.gc_orphans(&protected)?;
        Ok(true)
    }

    /// 当 CAS 池总占用超过 `pack_quota_bytes` 时按 LRU 淘汰非锁定分包并回收孤儿 blob。
    pub fn gc_packs_to_quota(&self) -> Result<Vec<String>, OtaError> {
        let mut evicted = Vec::new();
        while self.cas.total_bytes()? > self.config.pack_quota_bytes {
            let (victim, protected) = {
                let mut state = self
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let next_victim = state
                    .packs
                    .iter()
                    .filter(|(_, rec)| !rec.pinned)
                    .min_by_key(|(_, rec)| rec.last_used_ms)
                    .map(|(id, _)| id.clone());
                let Some(id) = next_victim else {
                    break;
                };
                state.packs.remove(&id);
                self.save_state(&state)?;
                (id, Self::protected_shas(&state))
            };
            self.cas.gc_orphans(&protected)?;
            evicted.push(victim);
        }
        Ok(evicted)
    }
}
