//! `device.update`：定期拉取外部 JSON 规则快照，支持 ETag 协商、字节上限、SHA-256 常量时间校验与内存预编译验证后再原子切换。

use crate::device::metrics;
use crate::device::rules::{CompiledRuleSet, RuleReloadSummary};
use crate::device::{DeviceDetector, DeviceError};
use crate::http_client::HttpClient;
use kxed_core::plugin::{PluginResult, PluginStopToken};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use subtle::ConstantTimeEq;

pub(crate) struct Update {
    pub(crate) detector: Arc<DeviceDetector>,
    pub(crate) client: Arc<HttpClient>,
    pub(crate) url: String,
    pub(crate) timeout: Duration,
    pub(crate) expected_sha256: Option<String>,
    pub(crate) max_rules_bytes: usize,
    pub(crate) builtin_fallback: bool,
    pub(crate) persist_path: Option<PathBuf>,
}

enum RefreshOutcome {
    Reloaded {
        summary: RuleReloadSummary,
        etag: Option<String>,
    },
    NotModified,
}

impl Update {
    pub(crate) async fn run(self, interval: Duration, stop: PluginStopToken) -> PluginResult {
        let mut last_etag: Option<String> = None;
        loop {
            tokio::select! {
                () = stop.cancelled() => return Ok(()),
                () = tokio::time::sleep(interval) => {}
            }
            let outcome = tokio::select! {
                () = stop.cancelled() => return Ok(()),
                outcome = self.refresh(last_etag.as_deref()) => outcome,
            };
            match outcome {
                Ok(RefreshOutcome::Reloaded { summary, etag }) => {
                    if etag.is_some() {
                        last_etag = etag;
                    }
                    metrics::record_rules_reload("reloaded");
                    tracing::info!(
                        version = summary.version.as_deref().unwrap_or("unnamed"),
                        rules = summary.rule_count,
                        "device detection rules were reloaded"
                    );
                }
                Ok(RefreshOutcome::NotModified) => {
                    metrics::record_rules_reload("not_modified");
                    tracing::debug!("device detection rules not modified (304)");
                }
                Err(error) => {
                    let metric_outcome = match &error {
                        DeviceError::InvalidRules(_) | DeviceError::DigestMismatch => "invalid",
                        DeviceError::RulesIo(_) | DeviceError::UpdateFailed(_) => "failed",
                    };
                    metrics::record_rules_reload(metric_outcome);
                    tracing::warn!(
                        error = %error,
                        "device detection rules update failed; keeping current rules"
                    );
                }
            }
        }
    }

    async fn refresh(&self, etag: Option<&str>) -> Result<RefreshOutcome, DeviceError> {
        let mut request = self.client.get(&self.url).timeout(self.timeout);
        if let Some(tag) = etag {
            request = request.header("if-none-match", tag);
        }
        let response = request
            .send()
            .await
            .map_err(|error| DeviceError::UpdateFailed(error.to_string()))?;
        if response.status().as_u16() == 304 {
            return Ok(RefreshOutcome::NotModified);
        }
        let response = response
            .error_for_status()
            .map_err(|error| DeviceError::UpdateFailed(error.to_string()))?;
        let next_etag = response.header("etag").map(str::to_owned);
        let bytes = response.bytes().to_vec();
        if bytes.len() > self.max_rules_bytes {
            return Err(DeviceError::InvalidRules(format!(
                "remote snapshot exceeds max_rules_bytes ({} > {})",
                bytes.len(),
                self.max_rules_bytes
            )));
        }
        if let Some(expected) = &self.expected_sha256 {
            verify_sha256(&bytes, expected)?;
        }
        let max_rules_bytes = self.max_rules_bytes;
        let builtin_fallback = self.builtin_fallback;
        let persist_path = self.persist_path.clone();
        let compiled = tokio::task::spawn_blocking(move || {
            let compiled =
                CompiledRuleSet::from_json_bytes(&bytes, max_rules_bytes, builtin_fallback)?;
            if let Some(path) = persist_path {
                persist_atomic(&bytes, &path)?;
            }
            Ok::<_, DeviceError>(compiled)
        })
        .await
        .map_err(|error| {
            DeviceError::UpdateFailed(format!("rules compile task failed: {error}"))
        })??;
        let summary = self.detector.replace_rules(compiled);
        Ok(RefreshOutcome::Reloaded {
            summary,
            etag: next_etag,
        })
    }
}

fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<(), DeviceError> {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let actual_hex = const_hex::encode(hasher.finalize());
    let matches = actual_hex.len() == expected_hex.len()
        && bool::from(actual_hex.as_bytes().ct_eq(expected_hex.as_bytes()));
    if matches {
        Ok(())
    } else {
        Err(DeviceError::DigestMismatch)
    }
}

/// 先写同目录独立临时文件并 sync，再原子替换目标路径，避免并发或中途断电留下半截规则文件。
fn persist_atomic(bytes: &[u8], path: &Path) -> Result<(), DeviceError> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut staged = tempfile::NamedTempFile::new_in(dir).map_err(|error| {
        DeviceError::RulesIo(format!("{} cannot stage rules: {error}", dir.display()))
    })?;
    staged
        .write_all(bytes)
        .and_then(|()| staged.as_file().sync_all())
        .map_err(|error| {
            DeviceError::RulesIo(format!(
                "cannot write staged rules next to {}: {error}",
                path.display()
            ))
        })?;
    staged.persist(path).map_err(|error| {
        DeviceError::RulesIo(format!(
            "{} could not be replaced: {}",
            path.display(),
            error.error
        ))
    })?;
    Ok(())
}
