//! 静态资产解析与底座更新文件/zstd 补丁校验消费。

use super::crypto::{OtaError, normalize_rel_path, sha256_hex};
use super::manifest::{PatchAsset, PlatformAsset};
use super::{OtaManager, ResolvedAsset, content_type_for_path, is_entry_or_manifest};
use std::io::Cursor;

impl OtaManager {
    /// 按当前激活槽或内置兜底包解析静态资产，并附带防缓存入口头与强 CSP。
    pub fn resolve_asset(&self, raw_path: &str) -> Result<Option<ResolvedAsset>, OtaError> {
        let rel = normalize_rel_path(raw_path)?;
        if rel == "sw.js" || rel.ends_with("/sw.js") {
            return Ok(None);
        }
        let active_lookup = {
            let state = self
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state
                .active_slot
                .and_then(|s| state.slot(s))
                .and_then(|rec| {
                    rec.files
                        .get(&rel)
                        .or_else(|| rec.files.get("index.html"))
                        .map(|sha| (sha.clone(), rec.build))
                })
        };
        if let Some((sha, build)) = active_lookup {
            if let Some(bytes) = self.cas.get(&sha)? {
                let cache_control = if is_entry_or_manifest(&rel) {
                    "no-store"
                } else {
                    "public, max-age=31536000, immutable"
                };
                return Ok(Some(ResolvedAsset {
                    bytes,
                    content_type: content_type_for_path(&rel),
                    cache_control,
                    etag: format!("\"b-{build}-{}\"", &sha[..12.min(sha.len())]),
                    csp: self.config.csp.clone(),
                }));
            }
        }
        let builtin = self
            .builtin
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let fallback = builtin.get(&rel).or_else(|| builtin.get("index.html"));
        Ok(fallback.map(|bytes| ResolvedAsset {
            bytes: bytes.clone(),
            content_type: content_type_for_path(&rel),
            cache_control: "no-store",
            etag: "\"builtin\"".to_owned(),
            csp: self.config.csp.clone(),
        }))
    }

    pub fn verify_runtime_download(asset: &PlatformAsset, bytes: &[u8]) -> Result<(), OtaError> {
        let Some(expected) = &asset.sha256 else {
            return Err(OtaError::InvalidInput(
                "platform runtime asset has no sha256 digest".to_owned(),
            ));
        };
        let actual = sha256_hex(bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            return Err(OtaError::Crypto(format!(
                "runtime asset sha256 mismatch: expected {expected}, got {actual}"
            )));
        }
        Ok(())
    }

    /// 消费底座 zstd 差分补丁并校验产物 SHA-256。
    pub fn apply_runtime_zstd_patch(
        base_bytes: &[u8],
        patch: &PatchAsset,
        patch_bytes: &[u8],
        target_sha256: &str,
    ) -> Result<Vec<u8>, OtaError> {
        let patch_actual = sha256_hex(patch_bytes);
        if !patch_actual.eq_ignore_ascii_case(&patch.sha256) {
            return Err(OtaError::Crypto(format!(
                "zstd patch sha256 mismatch: expected {}, got {patch_actual}",
                patch.sha256
            )));
        }
        let mut decoder =
            zstd::stream::Decoder::with_dictionary(Cursor::new(patch_bytes), base_bytes).map_err(
                |err| OtaError::InvalidInput(format!("zstd decoder init failed: {err}")),
            )?;
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut decoder, &mut out)?;
        let out_sha = sha256_hex(&out);
        if !out_sha.eq_ignore_ascii_case(target_sha256) {
            return Err(OtaError::Crypto(format!(
                "patched runtime sha256 mismatch: expected {target_sha256}, got {out_sha}"
            )));
        }
        Ok(out)
    }
}
