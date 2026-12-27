use super::TusError;
use super::session::TusStorageState;
use super::storage::{
    PendingCommit, delete_ignore_not_found, delete_or_ignore_not_found, load_tail,
};
use crate::object_store::{ObjectPath, ObjectStoreClient};
use bytes::{Bytes, BytesMut};
use object_store::PutResult;
use object_store::multipart::PartId;

pub(crate) struct MultipartStage<'a> {
    pub(crate) store: &'a ObjectStoreClient,
    pub(crate) target_path: &'a ObjectPath,
    pub(crate) multipart_id: &'a str,
    pub(crate) tail_key: &'a str,
    pub(crate) tail_len: u64,
    pub(crate) existing_parts: &'a [String],
    pub(crate) part_size: usize,
    pub(crate) chunk: Bytes,
    pub(crate) is_final: bool,
}

pub(crate) async fn stage_multipart(
    stage: MultipartStage<'_>,
) -> Result<(TusStorageState, PendingCommit), TusError> {
    let multipart = stage
        .store
        .multipart_store()
        .ok_or(TusError::MultipartUnsupported)?;
    let tail_path = ObjectPath::parse(stage.tail_key)
        .map_err(|error| TusError::SessionFailed(format!("invalid staging key: {error}")))?;
    let mut buffer = if stage.tail_len > 0 {
        let existing = load_tail(stage.store, &tail_path, stage.tail_len).await?;
        let mut combined = BytesMut::with_capacity(existing.len() + stage.chunk.len());
        combined.extend_from_slice(&existing);
        combined.extend_from_slice(&stage.chunk);
        combined
    } else {
        BytesMut::from(stage.chunk.as_ref())
    };
    let mut parts = stage.existing_parts.to_vec();
    let id_owned = stage.multipart_id.to_owned();

    // 除最后一片外每次只上传严格等于 part_size 的整片，同时满足 S3 >= 5 MiB 与 R2 等长分片约束。
    while buffer.len() >= stage.part_size {
        let full_part = buffer.split_to(stage.part_size).freeze();
        let part_idx = parts.len();
        let part_id = stage
            .store
            .bounded(multipart.put_part(stage.target_path, &id_owned, part_idx, full_part.into()))
            .await?;
        parts.push(part_id.content_id);
    }

    if stage.is_final {
        if !buffer.is_empty() {
            let last_part = buffer.freeze();
            let part_idx = parts.len();
            let part_id = stage
                .store
                .bounded(multipart.put_part(
                    stage.target_path,
                    &id_owned,
                    part_idx,
                    last_part.into(),
                ))
                .await?;
            parts.push(part_id.content_id);
        }
        let next = TusStorageState::Multipart {
            multipart_id: id_owned.clone(),
            tail_key: stage.tail_key.to_owned(),
            tail_len: 0,
            parts: parts.clone(),
        };
        let cleanup = (stage.tail_len > 0).then(|| stage.tail_key.to_owned());
        return Ok((
            next,
            PendingCommit::MultipartComplete {
                multipart_id: id_owned,
                parts,
                tail_key: cleanup,
            },
        ));
    }

    let next_tail_len = buffer.len() as u64;
    if !buffer.is_empty() {
        stage.store.put(&tail_path, buffer.freeze()).await?;
    } else if stage.tail_len > 0 {
        delete_ignore_not_found(stage.store, &tail_path).await;
    }
    let next = TusStorageState::Multipart {
        multipart_id: id_owned,
        tail_key: stage.tail_key.to_owned(),
        tail_len: next_tail_len,
        parts,
    };
    Ok((next, PendingCommit::InProgress))
}

pub(crate) async fn complete_multipart(
    store: &ObjectStoreClient,
    target_path: &ObjectPath,
    multipart_id: &str,
    parts: Vec<String>,
    tail_key: Option<String>,
) -> Result<PutResult, TusError> {
    let multipart = store
        .multipart_store()
        .ok_or(TusError::MultipartUnsupported)?;
    let part_ids = parts
        .into_iter()
        .map(|content_id| PartId { content_id })
        .collect();
    let result = store
        .bounded_commit(multipart.complete_multipart(
            target_path,
            &multipart_id.to_owned(),
            part_ids,
        ))
        .await?;
    store.mirror_object(target_path).await?;
    if let Some(key) = tail_key
        && let Ok(path) = ObjectPath::parse(&key)
    {
        delete_ignore_not_found(store, &path).await;
    }
    Ok(result)
}

pub(crate) async fn abort_multipart(
    store: &ObjectStoreClient,
    target_path: &ObjectPath,
    multipart_id: &str,
    tail_key: &str,
    parts_count: usize,
) -> Result<u64, TusError> {
    let multipart = store
        .multipart_store()
        .ok_or(TusError::MultipartUnsupported)?;
    match store
        .bounded(multipart.abort_multipart(target_path, &multipart_id.to_owned()))
        .await
    {
        Ok(()) => {}
        Err(error) if error.is_not_found() => {}
        Err(error) => return Err(TusError::Store(error)),
    }
    let tail_path = ObjectPath::parse(tail_key)
        .map_err(|error| TusError::SessionFailed(format!("invalid staging key: {error}")))?;
    delete_or_ignore_not_found(store, &tail_path).await?;
    Ok(parts_count.max(1) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::object_store::ObjectStoreError;
    use kxed_core::{CallFailure, FailureClass};
    use object_store::multipart::MultipartStore;
    use object_store::{MultipartId, PutPayload};
    use std::sync::Arc;
    use std::time::Duration;

    #[derive(Debug)]
    struct HangingCompleteMultipart;

    #[async_trait::async_trait]
    impl MultipartStore for HangingCompleteMultipart {
        async fn create_multipart(&self, _path: &ObjectPath) -> object_store::Result<MultipartId> {
            Ok("mp-1".to_owned())
        }

        async fn put_part(
            &self,
            _path: &ObjectPath,
            _id: &MultipartId,
            _part_idx: usize,
            _data: PutPayload,
        ) -> object_store::Result<PartId> {
            Ok(PartId {
                content_id: "etag-0".to_owned(),
            })
        }

        async fn complete_multipart(
            &self,
            _path: &ObjectPath,
            _id: &MultipartId,
            _parts: Vec<PartId>,
        ) -> object_store::Result<PutResult> {
            std::future::pending().await
        }

        async fn abort_multipart(
            &self,
            _path: &ObjectPath,
            _id: &MultipartId,
        ) -> object_store::Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn complete_multipart_timeout_maps_to_indeterminate_commit_unknown() {
        let store = ObjectStoreClient::memory()
            .with_multipart_store(Arc::new(HangingCompleteMultipart))
            .with_timeout(Duration::from_millis(30));
        let path = ObjectPath::from("uploads/big.bin");
        let error = complete_multipart(&store, &path, "mp-1", vec!["etag-0".to_owned()], None)
            .await
            .expect_err("hanging complete_multipart must time out");
        assert!(
            matches!(error, TusError::Store(ObjectStoreError::CommitUnknown)),
            "{error:?}"
        );
        assert_eq!(error.class(), FailureClass::Indeterminate);
    }
}
