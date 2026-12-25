//! 内容寻址共享资产池（`assets-cas/<sha256>`）：增量差量计算、SHA-256 原子落盘与孤儿 GC。

use crate::ota::crypto::{OtaError, sha256_hex, validate_segment};
use crate::ota::manifest::AssetEntry;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct GcReport {
    pub removed_blobs: usize,
    pub freed_bytes: u64,
}

#[derive(Clone, Debug)]
pub struct CasPool {
    dir: PathBuf,
}

impl CasPool {
    pub fn open(root: &Path) -> Result<Self, OtaError> {
        let dir = root.join("assets-cas");
        fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn blob_path(&self, sha256: &str) -> Result<PathBuf, OtaError> {
        let lower = sha256.to_ascii_lowercase();
        validate_segment(&lower, "sha256", 64)?;
        if lower.len() != 64 || !lower.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(OtaError::InvalidInput(format!(
                "invalid sha256 hex digest: {sha256}"
            )));
        }
        Ok(self.dir.join(lower))
    }

    pub fn has(&self, sha256: &str) -> bool {
        self.blob_path(sha256).is_ok_and(|path| path.is_file())
    }

    pub fn get(&self, sha256: &str) -> Result<Option<Vec<u8>>, OtaError> {
        let path = self.blob_path(sha256)?;
        if !path.is_file() {
            return Ok(None);
        }
        let bytes = fs::read(&path)?;
        if sha256_hex(&bytes) != sha256.to_ascii_lowercase() {
            return Err(OtaError::Crypto(format!("corrupted CAS blob {sha256}")));
        }
        Ok(Some(bytes))
    }

    /// 校验 SHA-256 后原子写入共享池；已存在且完整时零重复写入。
    pub fn put(&self, expected_sha256: &str, bytes: &[u8]) -> Result<PathBuf, OtaError> {
        let expected = expected_sha256.to_ascii_lowercase();
        let target = self.blob_path(&expected)?;
        let actual = sha256_hex(bytes);
        if actual != expected {
            return Err(OtaError::Crypto(format!(
                "CAS blob digest mismatch: expected {expected}, got {actual}"
            )));
        }
        if target.is_file() {
            return Ok(target);
        }
        let tmp = self
            .dir
            .join(format!(".tmp-{}-{}", expected, uuid::Uuid::new_v4()));
        fs::write(&tmp, bytes)?;
        fs::rename(&tmp, &target)?;
        Ok(target)
    }

    /// 返回尚未存在于本地 CAS 共享池的增量资产列表。
    pub fn missing<'a>(&self, entries: &'a [AssetEntry]) -> Vec<&'a AssetEntry> {
        entries.iter().filter(|e| !self.has(&e.sha256)).collect()
    }

    pub fn total_bytes(&self) -> Result<u64, OtaError> {
        let mut total = 0u64;
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.') {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                if meta.is_file() {
                    total = total.saturating_add(meta.len());
                }
            }
        }
        Ok(total)
    }

    /// 清理不再被激活槽、可回滚健康槽与活跃分包引用的孤儿 blob。
    pub fn gc_orphans(&self, protected_shas: &BTreeSet<String>) -> Result<GcReport, OtaError> {
        let mut report = GcReport::default();
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') || !path.is_file() {
                continue;
            }
            if !protected_shas.contains(&name.to_ascii_lowercase()) {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                if fs::remove_file(&path).is_ok() {
                    report.removed_blobs += 1;
                    report.freed_bytes = report.freed_bytes.saturating_add(len);
                }
            }
        }
        Ok(report)
    }
}
