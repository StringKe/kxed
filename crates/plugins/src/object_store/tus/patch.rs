use super::hooks::TusCompletedUpload;
use super::protocol::{is_valid_upload_id, now_unix_ms};
use super::service::{release_lock, PatchOutcome, TusService};
use super::session::{storage_retention, TusSession};
use super::storage::{commit_final, stage_chunk, PendingCommit, StageInput};
use super::TusError;
use crate::object_store::ObjectPath;
use bytes::Bytes;

impl TusService {
    pub(crate) async fn patch_upload(
        &self,
        upload_id: &str,
        expected_offset: u64,
        chunk: Bytes,
    ) -> Result<PatchOutcome, TusError> {
        if !is_valid_upload_id(upload_id) {
            return Err(TusError::NotFound);
        }
        if self.store().is_read_only() {
            return Err(TusError::ReadOnly);
        }
        let config = self.config();
        let lock = self
            .sessions()
            .lock(upload_id, config.lock_lease, config.lock_wait)
            .await?;
        let outcome = self.patch_locked(upload_id, expected_offset, chunk).await;
        release_lock(lock).await;
        outcome
    }

    async fn patch_locked(
        &self,
        upload_id: &str,
        expected_offset: u64,
        chunk: Bytes,
    ) -> Result<PatchOutcome, TusError> {
        let config = self.config();
        let session = self
            .sessions()
            .get(upload_id)
            .await?
            .ok_or(TusError::NotFound)?;
        let now_ms = now_unix_ms();
        if session.is_expired_at(now_ms) {
            return Err(TusError::NotFound);
        }
        if expected_offset != session.offset {
            return Err(TusError::OffsetConflict {
                expected: session.offset,
                actual: expected_offset,
            });
        }
        let new_offset =
            session
                .offset
                .checked_add(chunk.len() as u64)
                .ok_or(TusError::TooLarge {
                    max_bytes: session.upload_length,
                })?;
        if new_offset > session.upload_length {
            return Err(TusError::TooLarge {
                max_bytes: session.upload_length,
            });
        }
        let target_path = ObjectPath::parse(&session.target_path).map_err(|error| {
            TusError::SessionFailed(format!("stored target_path is invalid: {error}"))
        })?;
        let (next_storage, pending) = stage_chunk(StageInput {
            store: self.store(),
            staging_prefix: &config.staging_prefix,
            target_path: &target_path,
            storage: &session.storage,
            offset: session.offset,
            upload_length: session.upload_length,
            part_size: config.part_size,
            chunk,
        })
        .await?;

        let lifetime_ms = u64::try_from(config.session_lifetime.as_millis()).unwrap_or(u64::MAX);
        let next_session = TusSession {
            offset: new_offset,
            version: session.version.saturating_add(1),
            expires_at_ms: now_ms.saturating_add(lifetime_ms),
            storage: next_storage,
            snapshot: Vec::new(),
            ..session.clone()
        };
        let retention = storage_retention(config.session_lifetime);
        // 在锁租约极端过期的情况下，用字节级 CAS 拦截并发冲突写入，防止偏移错位或重复提交。
        let swapped = self
            .sessions()
            .compare_and_swap(&session, &next_session, retention)
            .await?;
        if !swapped {
            return Err(TusError::OffsetConflict {
                expected: session.offset,
                actual: expected_offset,
            });
        }

        if matches!(pending, PendingCommit::InProgress) {
            return Ok(PatchOutcome {
                offset: new_offset,
                expires_at_secs: Some(next_session.expires_at_secs()),
            });
        }

        let put_result =
            commit_final(self.store(), &config.staging_prefix, &target_path, pending).await?;
        if let Err(error) = self.sessions().delete(upload_id).await {
            tracing::warn!(error = %error, upload_id, "object_store: failed to delete completed tus session");
        }
        self.hooks()
            .on_complete(&TusCompletedUpload {
                upload_id: upload_id.to_owned(),
                path: target_path,
                size: session.upload_length,
                metadata: session.metadata,
                e_tag: put_result.e_tag,
                version: put_result.version,
            })
            .await?;
        Ok(PatchOutcome {
            offset: new_offset,
            expires_at_secs: None,
        })
    }
}
