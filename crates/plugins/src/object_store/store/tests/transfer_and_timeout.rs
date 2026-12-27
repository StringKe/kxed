use bytes::Bytes;
use futures_util::stream::BoxStream;
use kxed_core::http::StatusCode;
use kxed_core::{AppErr, CallFailure, FailureClass};
use object_store::memory::InMemory;
use object_store::path::Path;
use object_store::{
    CopyOptions, GetOptions, GetResult, ListResult, MultipartUpload, ObjectMeta, ObjectStore,
    PutMultipartOptions, PutOptions, PutPayload, PutResult, Result, UploadPart,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::super::{ObjectStoreClient, ObjectStoreError};

#[derive(Debug, Default)]
struct UploadCounts {
    completed: AtomicUsize,
    aborted: AtomicUsize,
}

#[derive(Debug)]
struct TrackedStore {
    inner: InMemory,
    counts: Arc<UploadCounts>,
}

impl std::fmt::Display for TrackedStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "TrackedStore({})", self.inner)
    }
}

#[async_trait::async_trait]
impl ObjectStore for TrackedStore {
    async fn put_opts(
        &self,
        location: &Path,
        payload: PutPayload,
        opts: PutOptions,
    ) -> Result<PutResult> {
        self.inner.put_opts(location, payload, opts).await
    }

    async fn put_multipart_opts(
        &self,
        location: &Path,
        opts: PutMultipartOptions,
    ) -> Result<Box<dyn MultipartUpload>> {
        Ok(Box::new(TrackedUpload {
            inner: self.inner.put_multipart_opts(location, opts).await?,
            counts: self.counts.clone(),
        }))
    }

    async fn get_opts(&self, location: &Path, options: GetOptions) -> Result<GetResult> {
        self.inner.get_opts(location, options).await
    }

    fn delete_stream(
        &self,
        locations: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        self.inner.delete_stream(locations)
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
struct TrackedUpload {
    inner: Box<dyn MultipartUpload>,
    counts: Arc<UploadCounts>,
}

#[async_trait::async_trait]
impl MultipartUpload for TrackedUpload {
    fn put_part(&mut self, data: PutPayload) -> UploadPart {
        self.inner.put_part(data)
    }

    async fn complete(&mut self) -> Result<PutResult> {
        let result = self.inner.complete().await?;
        self.counts.completed.fetch_add(1, Ordering::SeqCst);
        Ok(result)
    }

    async fn abort(&mut self) -> Result<()> {
        let result = self.inner.abort().await;
        self.counts.aborted.fetch_add(1, Ordering::SeqCst);
        result
    }
}

#[derive(Debug)]
struct HangingStore;

impl std::fmt::Display for HangingStore {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("HangingStore")
    }
}

#[async_trait::async_trait]
impl ObjectStore for HangingStore {
    async fn put_opts(
        &self,
        _location: &Path,
        _payload: PutPayload,
        _opts: PutOptions,
    ) -> Result<PutResult> {
        std::future::pending().await
    }

    async fn put_multipart_opts(
        &self,
        _location: &Path,
        _opts: PutMultipartOptions,
    ) -> Result<Box<dyn MultipartUpload>> {
        std::future::pending().await
    }

    async fn get_opts(&self, _location: &Path, _options: GetOptions) -> Result<GetResult> {
        std::future::pending().await
    }

    fn delete_stream(
        &self,
        _locations: BoxStream<'static, Result<Path>>,
    ) -> BoxStream<'static, Result<Path>> {
        futures_util::stream::pending().boxed()
    }

    fn list(&self, _prefix: Option<&Path>) -> BoxStream<'static, Result<ObjectMeta>> {
        futures_util::stream::pending().boxed()
    }

    async fn list_with_delimiter(&self, _prefix: Option<&Path>) -> Result<ListResult> {
        std::future::pending().await
    }

    async fn copy_opts(&self, _from: &Path, _to: &Path, _options: CopyOptions) -> Result<()> {
        std::future::pending().await
    }

    async fn rename_opts(
        &self,
        _from: &Path,
        _to: &Path,
        _options: object_store::RenameOptions,
    ) -> Result<()> {
        std::future::pending().await
    }
}

use futures_util::StreamExt;

async fn wait_for_abort(counts: &UploadCounts, expected: usize) {
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while counts.aborted.load(Ordering::SeqCst) < expected {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("background abort should complete");
}

#[tokio::test]
async fn writer_bound_overflow_poisons_handle_and_rejects_finish() {
    let counts = Arc::new(UploadCounts::default());
    let stores = ObjectStoreClient::new(Arc::new(TrackedStore {
        inner: InMemory::new(),
        counts: counts.clone(),
    }));
    let key = Path::from("uploads/bounded.bin");
    let mut writer = stores.writer_bounded(&key, 4).await.unwrap();
    writer.write(Bytes::from_static(b"abc")).await.unwrap();

    let overflow = writer
        .write(Bytes::from_static(b"de"))
        .await
        .expect_err("writing beyond bound must fail");
    assert!(
        matches!(overflow, ObjectStoreError::Store(_)),
        "{overflow:?}"
    );

    let second = writer
        .write(Bytes::from_static(b"x"))
        .await
        .expect_err("poisoned writer must reject subsequent writes");
    assert_eq!(second.class(), FailureClass::Settled);

    let finished = writer
        .finish()
        .await
        .expect_err("poisoned writer must refuse finish");
    assert_eq!(finished.class(), FailureClass::Settled);

    wait_for_abort(&counts, 1).await;
    assert_eq!(counts.completed.load(Ordering::SeqCst), 0);
    assert!(!stores.exists(&key).await.unwrap());
}

#[tokio::test]
async fn dropping_unsettled_writer_triggers_background_abort() {
    let counts = Arc::new(UploadCounts::default());
    let stores = ObjectStoreClient::new(Arc::new(TrackedStore {
        inner: InMemory::new(),
        counts: counts.clone(),
    }));
    let key = Path::from("uploads/dropped.bin");
    {
        let mut writer = stores.writer(&key).await.unwrap();
        writer.write(Bytes::from_static(b"partial")).await.unwrap();
    }

    wait_for_abort(&counts, 1).await;
    assert_eq!(counts.completed.load(Ordering::SeqCst), 0);
    assert!(!stores.exists(&key).await.unwrap());

    let ok_key = Path::from("uploads/finished.bin");
    let mut ok_writer = stores.writer(&ok_key).await.unwrap();
    ok_writer
        .write(Bytes::from_static(b"complete"))
        .await
        .unwrap();
    ok_writer.finish().await.unwrap();
    tokio::task::yield_now().await;
    assert_eq!(counts.completed.load(Ordering::SeqCst), 1);
    assert_eq!(counts.aborted.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn non_idempotent_write_timeouts_are_indeterminate_while_reads_are_not_executed() {
    let stores =
        ObjectStoreClient::new(Arc::new(HangingStore)).with_timeout(Duration::from_millis(30));
    let key = Path::from("items/a.txt");
    let target = Path::from("items/b.txt");

    let read_err = stores.get(&key).await.unwrap_err();
    assert!(
        matches!(read_err, ObjectStoreError::TimedOut),
        "{read_err:?}"
    );
    assert_eq!(read_err.class(), FailureClass::NotExecuted);
    assert_eq!(
        AppErr::from(read_err).status(),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let head_err = stores.head(&key).await.unwrap_err();
    assert!(
        matches!(head_err, ObjectStoreError::TimedOut),
        "{head_err:?}"
    );
    assert_eq!(head_err.class(), FailureClass::NotExecuted);

    let create_err = stores.put_create(&key, "hello").await.unwrap_err();
    assert!(
        matches!(create_err, ObjectStoreError::CommitUnknown),
        "{create_err:?}"
    );
    assert_eq!(create_err.class(), FailureClass::Indeterminate);
    assert_eq!(
        AppErr::from(create_err).status(),
        StatusCode::GATEWAY_TIMEOUT
    );

    let rename_err = stores.rename(&key, &target).await.unwrap_err();
    assert!(
        matches!(rename_err, ObjectStoreError::CommitUnknown),
        "{rename_err:?}"
    );
    assert_eq!(rename_err.class(), FailureClass::Indeterminate);
    assert_eq!(
        AppErr::from(rename_err).status(),
        StatusCode::GATEWAY_TIMEOUT
    );
}
