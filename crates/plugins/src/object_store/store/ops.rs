use super::{
    MAX_LIST_PAGE, ObjectPage, ObjectReader, ObjectStoreClient, ObjectStoreError, ObjectWriter,
};
use crate::object_store::events::ObjectStoreOperation;
use futures_util::TryStreamExt;
use object_store::path::Path;
use object_store::{ObjectMeta, ObjectStoreExt};
use std::collections::BTreeMap;
use std::time::Instant;

impl ObjectStoreClient {
    /// 递归列出 `prefix`（按路径段匹配，`None` 为全部）下 key 排在 `after` 之后的对象，按 key 字典序取一页，`limit` 截到 `1..=MAX_LIST_PAGE`，整页受一次 `timeout` 约束。S3、内存存储与本机目录读够一页即停；`new` 接入的存储不保证列举顺序，每页都列完整个前缀再取最小的 `limit` 个，内存以一页为上限。
    pub async fn list(
        &self,
        prefix: Option<&Path>,
        after: Option<&Path>,
        limit: usize,
    ) -> Result<ObjectPage, ObjectStoreError> {
        let started = Instant::now();
        let limit = limit.clamp(1, MAX_LIST_PAGE);
        let outcome = if let Some(root) = &self.local_root {
            self.list_local(root.clone(), prefix, after, limit).await
        } else {
            let mut listing = match after {
                Some(after) => self.store.list_with_offset(prefix, after),
                None => self.store.list(prefix),
            };
            let sorted = self.sorted_listing;
            self.bounded(async move {
                let mut page = BTreeMap::new();
                let mut more = false;
                while let Some(meta) = listing.try_next().await? {
                    page.insert(meta.location.clone(), meta);
                    if page.len() > limit {
                        page.pop_last();
                        more = true;
                        if sorted {
                            break;
                        }
                    }
                }
                let objects: Vec<ObjectMeta> = page.into_values().collect();
                let next = objects
                    .last()
                    .filter(|_| more)
                    .map(|meta| meta.location.clone());
                Ok::<_, object_store::Error>(ObjectPage { objects, next })
            })
            .await
        };
        self.observe_read("list", prefix, None, started, outcome.as_ref().err());
        outcome
    }

    /// 复制到 `to`，已有的 `to` 被覆盖；源不存在时返回 `is_not_found` 的错误。S3 单次复制的对象上限是 5 GiB。
    pub async fn copy(&self, from: &Path, to: &Path) -> Result<(), ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            self.bounded(self.store.copy(from, to)).await?;
            self.mirror_object(to).await
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Copy,
            from,
            Some(to),
            None,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 移到 `to`，已有的 `to` 被覆盖。本机目录是一次原子改名；S3 与内存存储先复制再删源，中途失败或超时后源与目标可能都在。
    pub async fn rename(&self, from: &Path, to: &Path) -> Result<(), ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            self.bounded_commit(self.store.rename(from, to)).await?;
            self.mirror_rename(from, to).await
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Rename,
            from,
            Some(to),
            None,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 分段读取：每段是一次带 `If-Match` 的 range 请求，单独受 `timeout` 约束；读进内存的段占本句柄的读缓冲额度（`object_store.read_buffer_bytes` 或 [`ObjectStorePlugin::with_read_buffer_bytes`](crate::object_store::ObjectStorePlugin::with_read_buffer_bytes)）。
    pub async fn reader(&self, path: &Path) -> Result<ObjectReader, ObjectStoreError> {
        let meta = self.head(path).await?;
        Ok(ObjectReader::new(self.clone(), meta))
    }

    /// 分片上传：内容按段并发上传，[`ObjectWriter::finish`] 之后对象才可见；第一次 `write` 按单个上传的峰值一次取足本句柄的写缓冲额度（`object_store.write_buffer_bytes` 或 [`ObjectStorePlugin::with_write_buffer_bytes`](crate::object_store::ObjectStorePlugin::with_write_buffer_bytes)）。
    pub async fn writer(&self, path: &Path) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(self.clone(), path.clone(), upload, None))
    }

    /// 同 [`Self::writer`]，调用方已知内容不超过 `max_bytes` 字节：准入额度按 `min(max_bytes, 40 MiB)` 取，10 MiB 的上传不占 40 MiB；写入的字节累计超过 `max_bytes` 时 `write` 返回错误，调用方随后 [`ObjectWriter::abort`]。
    pub async fn writer_bounded(
        &self,
        path: &Path,
        max_bytes: u64,
    ) -> Result<ObjectWriter, ObjectStoreError> {
        let upload = self.bounded(self.store.put_multipart(path)).await?;
        Ok(ObjectWriter::new(
            self.clone(),
            path.clone(),
            upload,
            Some(max_bytes),
        ))
    }

    /// 由调用方自行施加超时并托管迟到落盘清理的复制操作（含镜像同步）。
    #[cfg(feature = "livecell-object-store")]
    pub(crate) async fn copy_unbounded(
        &self,
        from: &Path,
        to: &Path,
    ) -> Result<(), ObjectStoreError> {
        let started = Instant::now();
        let outcome = async {
            self.store
                .copy(from, to)
                .await
                .map_err(super::map_store_error)?;
            self.mirror_object(to).await
        }
        .await;
        self.observe_mutation(
            ObjectStoreOperation::Copy,
            from,
            Some(to),
            None,
            started,
            outcome.as_ref().err(),
        );
        outcome
    }

    /// 只列根目录一层：证明端点可达、凭据有效、bucket 存在，不读对象内容。
    pub(crate) async fn probe(&self) -> Result<(), ObjectStoreError> {
        self.bounded(self.store.list_with_delimiter(None))
            .await
            .map(|_| ())
    }
}
