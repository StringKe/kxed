use super::protocol::now_unix_ms;
use super::service::{release_lock, TusService};
use super::storage::abort_storage;
use crate::object_store::ObjectPath;
use std::collections::BTreeSet;

/// 单次 `sweep_expired` 每次向索引拉取的批量上限。
const SWEEP_BATCH_LIMIT: usize = 256;
/// 单次 `sweep_expired` 最多扫描的总轮次，防止故障期间无限空转。
const SWEEP_MAX_ROUNDS: usize = 32;

/// [`TusService::sweep_expired`] 的单次扫描回收统计。
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TusSweepReport {
    /// 本次清理完成的过期上传会话数。
    pub expired: u64,
    /// 本次成功调用 `abort_multipart` 中止的孤儿分片数。
    pub aborted_parts: u64,
    /// 清理过程中失败、保留待下次重试的会话数。
    pub errors: u64,
}

enum SweepStep {
    Cleaned { aborted_parts: u64 },
    Skipped,
    Error,
}

impl TusService {
    /// 扫描并清理过期未完成的上传会话、S3/R2 孤儿分片、暂存尾块与本机临时文件。
    pub async fn sweep_expired(&self) -> TusSweepReport {
        let mut report = TusSweepReport::default();
        let mut skipped = BTreeSet::new();
        for _ in 0..SWEEP_MAX_ROUNDS {
            let now_ms = now_unix_ms();
            let candidates = match self
                .sessions()
                .list_expired(now_ms, SWEEP_BATCH_LIMIT)
                .await
            {
                Ok(list) => list,
                Err(error) => {
                    tracing::warn!(error = %error, "object_store: failed to list expired tus sessions");
                    report.errors += 1;
                    break;
                }
            };
            let mut progressed = false;
            for upload_id in candidates {
                if skipped.contains(&upload_id) {
                    continue;
                }
                match self.sweep_one(&upload_id).await {
                    SweepStep::Cleaned { aborted_parts } => {
                        report.expired += 1;
                        report.aborted_parts += aborted_parts;
                        progressed = true;
                    }
                    SweepStep::Skipped => {
                        skipped.insert(upload_id);
                    }
                    SweepStep::Error => {
                        report.errors += 1;
                        skipped.insert(upload_id);
                    }
                }
            }
            if !progressed {
                break;
            }
        }
        report
    }

    async fn sweep_one(&self, upload_id: &str) -> SweepStep {
        let lock = match self
            .sessions()
            .try_lock(upload_id, self.config().lock_lease)
            .await
        {
            Ok(Some(lock)) => lock,
            Ok(None) => return SweepStep::Skipped,
            Err(error) => {
                tracing::warn!(error = %error, upload_id, "object_store: failed to lock expired tus session");
                return SweepStep::Error;
            }
        };
        let step = self.sweep_one_locked(upload_id).await;
        release_lock(lock).await;
        step
    }

    async fn sweep_one_locked(&self, upload_id: &str) -> SweepStep {
        let session = match self.sessions().get(upload_id).await {
            Ok(Some(session)) => session,
            Ok(None) => {
                let _ = self.sessions().delete(upload_id).await;
                return SweepStep::Skipped;
            }
            Err(error) => {
                tracing::warn!(error = %error, upload_id, "object_store: failed to read expired tus session");
                return SweepStep::Error;
            }
        };
        if !session.is_expired_at(now_unix_ms()) {
            return SweepStep::Skipped;
        }
        let Ok(target_path) = ObjectPath::parse(&session.target_path) else {
            let _ = self.sessions().delete(upload_id).await;
            return SweepStep::Error;
        };
        match abort_storage(
            self.store(),
            &self.config().staging_prefix,
            &target_path,
            &session.storage,
        )
        .await
        {
            Ok(aborted) => {
                if let Err(error) = self.sessions().delete(upload_id).await {
                    tracing::warn!(error = %error, upload_id, "object_store: failed to remove swept tus session");
                    return SweepStep::Error;
                }
                SweepStep::Cleaned {
                    aborted_parts: aborted.aborted_parts,
                }
            }
            Err(error) => {
                tracing::warn!(error = %error, upload_id, "object_store: failed to abort expired tus storage");
                SweepStep::Error
            }
        }
    }
}
