//! 大对象复制到镜像走分片上传：合并回包丢失（`CommitUnknown`）时同样在这次调用内重试，复制是幂等覆盖写。

use super::{ObjectStoreMirrorPolicy, WHOLE_OBJECT};
use crate::object_store::ObjectStoreClient;
use bytes::Bytes;
use futures_util::stream::BoxStream;
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{
    CopyOptions, GetOptions, GetResult, ListResult, MultipartUpload, ObjectMeta, ObjectStore,
    PutMultipartOptions, PutOptions, PutPayload, PutResult, Result, UploadPart,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 首次分片合并在 `InMemory` 里完成后挂起不回包，后续合并正常回包。
#[derive(Debug, Default)]
struct FirstCommitReplyLost {
    inner: InMemory,
    lost: Arc<AtomicBool>,
}

impl std::fmt::Display for FirstCommitReplyLost {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "FirstCommitReplyLost({})", self.inner)
    }
}

#[async_trait::async_trait]
impl ObjectStore for FirstCommitReplyLost {
    async fn put_opts(
        &self,
        path: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> Result<PutResult> {
        self.inner.put_opts(path, payload, opts).await
    }

    async fn put_multipart_opts(
        &self,
        path: &Path,
        opts: PutMultipartOptions,
    ) -> Result<Box<dyn MultipartUpload>> {
        Ok(Box::new(Upload {
            inner: self.inner.put_multipart_opts(path, opts).await?,
            lost: self.lost.clone(),
        }))
    }

    async fn get_opts(&self, path: &Path, options: GetOptions) -> Result<GetResult> {
        self.inner.get_opts(path, options).await
    }

    fn delete_stream(
        &self,
        paths: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        self.inner.delete_stream(paths)
    }

    fn list(&self, prefix: Option<&Path>) -> BoxStream<'static, Result<ObjectMeta>> {
        self.inner.list(prefix)
    }

    async fn list_with_delimiter(&self, prefix: Option<&Path>) -> Result<ListResult> {
        self.inner.list_with_delimiter(prefix).await
    }

    async fn copy_opts(&self, from: &Path, to: &Path, options: CopyOptions) -> Result<()> {
        self.inner.copy_opts(from, to, options).await
    }
}

#[derive(Debug)]
struct Upload {
    inner: Box<dyn MultipartUpload>,
    lost: Arc<AtomicBool>,
}

#[async_trait::async_trait]
impl MultipartUpload for Upload {
    fn put_part(&mut self, data: PutPayload) -> UploadPart {
        self.inner.put_part(data)
    }

    async fn complete(&mut self) -> Result<PutResult> {
        let merged = self.inner.complete().await?;
        if !self.lost.swap(true, Ordering::SeqCst) {
            return std::future::pending().await;
        }
        Ok(merged)
    }

    async fn abort(&mut self) -> Result<()> {
        self.inner.abort().await
    }
}

#[tokio::test]
async fn a_large_copy_whose_commit_reply_is_lost_is_retried() {
    let target = FirstCommitReplyLost::default();
    let lost = target.lost.clone();
    let mirror = ObjectStoreClient::new(Arc::new(target)).with_timeout(Duration::from_millis(100));
    let primary = ObjectStoreClient::new(Arc::new(InMemory::new())).with_mirror(
        "primary",
        mirror.clone(),
        ObjectStoreMirrorPolicy::Fail,
    );
    let key = Path::from("reports/large.bin");
    let content = Bytes::from(vec![7u8; WHOLE_OBJECT as usize + 1]);
    let mut writer = primary.writer(&key).await.unwrap();
    writer.write(content.clone()).await.unwrap();
    let written = writer.finish().await;
    assert!(written.is_ok(), "{:?}", written.err());
    assert!(
        lost.load(Ordering::SeqCst),
        "the first mirror commit lost its reply"
    );
    assert_eq!(mirror.get(&key).await.unwrap(), content);
}
