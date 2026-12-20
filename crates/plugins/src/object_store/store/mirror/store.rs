use super::super::{ObjectStoreClient, ObjectStoreError};
use async_trait::async_trait;
use bytes::Bytes;
use futures_util::stream::{BoxStream, StreamExt};
use object_store::path::Path;
use object_store::{
    CopyOptions, GetOptions, GetResult, ListResult, MultipartUpload, ObjectMeta, ObjectStore,
    ObjectStoreExt, PutMultipartOptions, PutOptions, PutPayload, PutResult, RenameOptions,
};
use std::ops::Range;
use std::sync::Arc;

impl ObjectStoreClient {
    /// 底层存储，写入经本句柄的镜像：没配 `mirror_to` 时就是 [`Self::store`]。供只收 `Arc<dyn ObjectStore>` 的调用方（如 Livecell 上传处理器）使用，不支持分片上传；镜像失败按 `mirror_policy` 处理，`fail` 时以 `Generic` 错误返回，其 `source` 可 downcast 为 [`ObjectStoreError::Mirror`]，主存储已写入。
    pub fn mirrored_store(&self) -> Arc<dyn ObjectStore> {
        match self.mirror {
            Some(_) => Arc::new(MirroredStore(self.clone())),
            None => self.store.clone(),
        }
    }
}

#[derive(Debug)]
struct MirroredStore(ObjectStoreClient);

impl std::fmt::Display for MirroredStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "Mirrored({})", self.0.store)
    }
}

fn mirror_error(error: ObjectStoreError) -> object_store::Error {
    object_store::Error::Generic {
        store: "ObjectStoreMirror",
        source: Box::new(error),
    }
}

#[async_trait]
impl ObjectStore for MirroredStore {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        options: PutOptions,
    ) -> object_store::Result<PutResult> {
        let attributes = options.attributes.clone();
        let written = self
            .0
            .store
            .put_opts(location, payload.clone(), options)
            .await?;
        self.0
            .mirror_put(location, payload, attributes)
            .await
            .map_err(mirror_error)?;
        Ok(written)
    }

    async fn put_multipart_opts(
        &self,
        _: &Path,
        _: PutMultipartOptions,
    ) -> object_store::Result<Box<dyn MultipartUpload>> {
        Err(object_store::Error::NotSupported {
            source: "multipart upload through a mirrored store: use ObjectStoreClient::writer"
                .into(),
        })
    }

    async fn get_opts(
        &self,
        location: &Path,
        options: GetOptions,
    ) -> object_store::Result<GetResult> {
        self.0.store.get_opts(location, options).await
    }

    async fn get_ranges(
        &self,
        location: &Path,
        ranges: &[Range<u64>],
    ) -> object_store::Result<Vec<Bytes>> {
        self.0.store.get_ranges(location, ranges).await
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, object_store::Result<Path>>,
    ) -> BoxStream<'static, object_store::Result<Path>> {
        let client = self.0.clone();
        locations
            .then(move |location| {
                let client = client.clone();
                async move {
                    let path = location?;
                    let primary = client.store.delete(&path).await;
                    if let Ok(()) | Err(object_store::Error::NotFound { .. }) = &primary {
                        client.mirror_delete(&path).await.map_err(mirror_error)?;
                    }
                    primary.map(|()| path)
                }
            })
            .boxed()
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, object_store::Result<ObjectMeta>> {
        self.0.store.list(prefix)
    }

    fn list_with_offset(
        &self,
        prefix: Option<&Path>,
        offset: &Path,
    ) -> BoxStream<'static, object_store::Result<ObjectMeta>> {
        self.0.store.list_with_offset(prefix, offset)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> object_store::Result<ListResult> {
        self.0.store.list_with_delimiter(prefix).await
    }

    async fn copy_opts(
        &self,
        from: &Path,
        to: &Path,
        options: CopyOptions,
    ) -> object_store::Result<()> {
        self.0.store.copy_opts(from, to, options).await?;
        self.0.mirror_object(to).await.map_err(mirror_error)
    }

    async fn rename_opts(
        &self,
        from: &Path,
        to: &Path,
        options: RenameOptions,
    ) -> object_store::Result<()> {
        self.0.store.rename_opts(from, to, options).await?;
        self.0.mirror_rename(from, to).await.map_err(mirror_error)
    }
}
