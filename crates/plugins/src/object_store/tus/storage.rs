use super::local_staging::{
    create_local_staging_file, remove_local_file, rename_local_file, resolve_local_staging,
    resolve_local_target, write_local_chunk,
};
use super::multipart_staging::{
    abort_multipart, complete_multipart, stage_multipart, MultipartStage,
};
use super::session::TusStorageState;
use super::TusError;
use crate::object_store::{ObjectPath, ObjectStoreClient};
use bytes::{Bytes, BytesMut};
use object_store::PutResult;

/// `stage_chunk` 的产物：中间块已持久化或已就绪，最终落盘动作留待会话 CAS 确认后执行。
pub(crate) enum PendingCommit {
    InProgress,
    LocalRename {
        staging_name: String,
    },
    SinglePut {
        payload: Bytes,
        tail_key: Option<String>,
    },
    MultipartComplete {
        multipart_id: String,
        parts: Vec<String>,
        tail_key: Option<String>,
    },
}

/// 终止或过期清理的结果统计。
pub(crate) struct AbortOutcome {
    pub(crate) aborted_parts: u64,
}

pub(crate) struct StageInput<'a> {
    pub(crate) store: &'a ObjectStoreClient,
    pub(crate) staging_prefix: &'a str,
    pub(crate) target_path: &'a ObjectPath,
    pub(crate) storage: &'a TusStorageState,
    pub(crate) offset: u64,
    pub(crate) upload_length: u64,
    pub(crate) part_size: u64,
    pub(crate) chunk: Bytes,
}

/// 按后端能力与文件总长初始化存储状态：本机目录走直写临时文件，小对象走单对象暂存，大对象走 Multipart。
pub(crate) async fn init_storage(
    store: &ObjectStoreClient,
    staging_prefix: &str,
    upload_id: &str,
    target_path: &ObjectPath,
    upload_length: u64,
    part_size: u64,
) -> Result<TusStorageState, TusError> {
    if store.is_read_only() {
        return Err(TusError::ReadOnly);
    }
    if let Some(root) = store.local_root() {
        let _ = resolve_local_target(root, target_path)?;
        let staging_name = format!("{upload_id}.part");
        let file_path = resolve_local_staging(root, staging_prefix, &staging_name)?;
        create_local_staging_file(file_path).await?;
        return Ok(TusStorageState::LocalFile { staging_name });
    }
    let prefix = staging_prefix.trim_matches('/');
    let tail_key = format!("{prefix}/{upload_id}/tail");
    if upload_length < part_size {
        return Ok(TusStorageState::SingleStaging {
            tail_key,
            tail_len: 0,
        });
    }
    let multipart = store
        .multipart_store()
        .ok_or(TusError::MultipartUnsupported)?;
    let multipart_id = store
        .bounded(multipart.create_multipart(target_path))
        .await?;
    Ok(TusStorageState::Multipart {
        multipart_id,
        tail_key,
        tail_len: 0,
        parts: Vec::new(),
    })
}

/// 处理 `Upload-Length == 0` 的空文件：直接单次 `put` 落空对象。
pub(crate) async fn commit_empty(
    store: &ObjectStoreClient,
    target_path: &ObjectPath,
) -> Result<PutResult, TusError> {
    if store.is_read_only() {
        return Err(TusError::ReadOnly);
    }
    Ok(store.put(target_path, Bytes::new()).await?)
}

/// 将本次 `PATCH` 字节写入持久化暂存区或固定大小分片，并返回更新后的存储状态与待提交动作。
pub(crate) async fn stage_chunk(
    input: StageInput<'_>,
) -> Result<(TusStorageState, PendingCommit), TusError> {
    if input.store.is_read_only() {
        return Err(TusError::ReadOnly);
    }
    let new_offset =
        input
            .offset
            .checked_add(input.chunk.len() as u64)
            .ok_or(TusError::TooLarge {
                max_bytes: input.upload_length,
            })?;
    let is_final = new_offset == input.upload_length;

    match input.storage {
        TusStorageState::LocalFile { staging_name } => {
            let root = input.store.local_root().ok_or_else(|| {
                TusError::SessionFailed("local staging requires a local object store".to_owned())
            })?;
            let file_path = resolve_local_staging(root, input.staging_prefix, staging_name)?;
            if !input.chunk.is_empty() {
                write_local_chunk(file_path, input.offset, input.chunk).await?;
            }
            let commit = if is_final {
                PendingCommit::LocalRename {
                    staging_name: staging_name.clone(),
                }
            } else {
                PendingCommit::InProgress
            };
            Ok((input.storage.clone(), commit))
        }
        TusStorageState::SingleStaging { tail_key, tail_len } => {
            stage_single(input.store, tail_key, *tail_len, input.chunk, is_final).await
        }
        TusStorageState::Multipart {
            multipart_id,
            tail_key,
            tail_len,
            parts,
        } => {
            stage_multipart(MultipartStage {
                store: input.store,
                target_path: input.target_path,
                multipart_id,
                tail_key,
                tail_len: *tail_len,
                existing_parts: parts,
                part_size: input.part_size as usize,
                chunk: input.chunk,
                is_final,
            })
            .await
        }
    }
}

async fn stage_single(
    store: &ObjectStoreClient,
    tail_key: &str,
    tail_len: u64,
    chunk: Bytes,
    is_final: bool,
) -> Result<(TusStorageState, PendingCommit), TusError> {
    let tail_path = ObjectPath::parse(tail_key)
        .map_err(|error| TusError::SessionFailed(format!("invalid staging key: {error}")))?;
    let combined = if tail_len > 0 {
        let existing = load_tail(store, &tail_path, tail_len).await?;
        concat_bytes(existing, chunk)
    } else {
        chunk
    };
    if is_final {
        let next = TusStorageState::SingleStaging {
            tail_key: tail_key.to_owned(),
            tail_len: 0,
        };
        let cleanup = (tail_len > 0).then(|| tail_key.to_owned());
        return Ok((
            next,
            PendingCommit::SinglePut {
                payload: combined,
                tail_key: cleanup,
            },
        ));
    }
    let next_len = combined.len() as u64;
    if next_len > tail_len {
        store.put(&tail_path, combined).await?;
    }
    let next = TusStorageState::SingleStaging {
        tail_key: tail_key.to_owned(),
        tail_len: next_len,
    };
    Ok((next, PendingCommit::InProgress))
}

/// 会话 CAS 确认之后将暂存数据原子发布为最终对象并清理尾块。
pub(crate) async fn commit_final(
    store: &ObjectStoreClient,
    staging_prefix: &str,
    target_path: &ObjectPath,
    commit: PendingCommit,
) -> Result<PutResult, TusError> {
    match commit {
        PendingCommit::InProgress => Err(TusError::SessionFailed(
            "commit_final called for in-progress upload".to_owned(),
        )),
        PendingCommit::LocalRename { staging_name } => {
            let root = store.local_root().ok_or_else(|| {
                TusError::SessionFailed("local rename requires a local object store".to_owned())
            })?;
            let staging_file = resolve_local_staging(root, staging_prefix, &staging_name)?;
            let final_file = resolve_local_target(root, target_path)?;
            rename_local_file(staging_file, final_file).await?;
            store.mirror_object(target_path).await?;
            let meta = store.head(target_path).await.ok();
            Ok(PutResult {
                e_tag: meta.as_ref().and_then(|value| value.e_tag.clone()),
                version: meta.and_then(|value| value.version),
                extensions: Default::default(),
            })
        }
        PendingCommit::SinglePut { payload, tail_key } => {
            let result = store.put(target_path, payload).await?;
            if let Some(key) = tail_key {
                if let Ok(path) = ObjectPath::parse(&key) {
                    delete_ignore_not_found(store, &path).await;
                }
            }
            Ok(result)
        }
        PendingCommit::MultipartComplete {
            multipart_id,
            parts,
            tail_key,
        } => complete_multipart(store, target_path, &multipart_id, parts, tail_key).await,
    }
}

/// 中止上传或回收过期孤儿资源：调用 `abort_multipart`、删除暂存尾块或本机临时文件。
pub(crate) async fn abort_storage(
    store: &ObjectStoreClient,
    staging_prefix: &str,
    target_path: &ObjectPath,
    storage: &TusStorageState,
) -> Result<AbortOutcome, TusError> {
    match storage {
        TusStorageState::LocalFile { staging_name } => {
            if let Some(root) = store.local_root() {
                let file_path = resolve_local_staging(root, staging_prefix, staging_name)?;
                remove_local_file(file_path).await?;
            }
            Ok(AbortOutcome { aborted_parts: 0 })
        }
        TusStorageState::SingleStaging { tail_key, .. } => {
            let tail_path = ObjectPath::parse(tail_key).map_err(|error| {
                TusError::SessionFailed(format!("invalid staging key: {error}"))
            })?;
            delete_or_ignore_not_found(store, &tail_path).await?;
            Ok(AbortOutcome { aborted_parts: 0 })
        }
        TusStorageState::Multipart {
            multipart_id,
            tail_key,
            parts,
            ..
        } => {
            let aborted_parts =
                abort_multipart(store, target_path, multipart_id, tail_key, parts.len()).await?;
            Ok(AbortOutcome { aborted_parts })
        }
    }
}

pub(crate) async fn load_tail(
    store: &ObjectStoreClient,
    tail_path: &ObjectPath,
    expected_len: u64,
) -> Result<Bytes, TusError> {
    let data = store.get(tail_path).await?;
    if data.len() as u64 != expected_len {
        return Err(TusError::SessionFailed(format!(
            "staging tail length mismatch: expected {expected_len}, found {}",
            data.len()
        )));
    }
    Ok(data)
}

fn concat_bytes(first: Bytes, second: Bytes) -> Bytes {
    if second.is_empty() {
        return first;
    }
    if first.is_empty() {
        return second;
    }
    let mut merged = BytesMut::with_capacity(first.len() + second.len());
    merged.extend_from_slice(&first);
    merged.extend_from_slice(&second);
    merged.freeze()
}

pub(crate) async fn delete_ignore_not_found(store: &ObjectStoreClient, path: &ObjectPath) {
    if let Err(error) = delete_or_ignore_not_found(store, path).await {
        tracing::warn!(error = %error, "object_store: failed to clean up tus staging tail");
    }
}

pub(crate) async fn delete_or_ignore_not_found(
    store: &ObjectStoreClient,
    path: &ObjectPath,
) -> Result<(), TusError> {
    match store.delete(path).await {
        Ok(()) => Ok(()),
        Err(error) if error.is_not_found() => Ok(()),
        Err(error) => Err(TusError::Store(error)),
    }
}
