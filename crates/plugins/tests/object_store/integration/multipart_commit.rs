//! 分片上传的合并请求在存储端已生效、回包却没在 `timeout` 内回来：`finish` 报结局未知（504 `object_store_commit_unknown`），不报暂不可用；后台 abort 随后得到 404（S3 的 NoSuchUpload），这说明合并已经生效，不记成清理失败。
//! 还在等分片、合并请求没有发出就超时时仍是 503 `TimedOut`。

use crate::logs::Logs;
use bytes::Bytes;
use futures_util::stream::BoxStream;
use kxed_core::http::StatusCode;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::{AppErr, CallFailure, FailureClass};
use kxed_plugins::object_store::object_store::memory::InMemory;
use kxed_plugins::object_store::object_store::path::Path;
use kxed_plugins::object_store::object_store::{
    CopyOptions, Error as StoreError, GetOptions, GetResult, ListResult, MultipartUpload,
    ObjectMeta, ObjectStore, PutMultipartOptions, PutOptions, PutPayload, PutResult, Result,
    UploadPart,
};
use kxed_plugins::object_store::{ObjectStoreClient, ObjectStoreError};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use tracing::Level;

const ALREADY_GONE: &str = "already completed or aborted";

/// 合并在 `InMemory` 里完成后挂起不回包；之后的 abort 像 S3 一样返回 404。`stall_parts` 让分片请求挂起不回，合并来不及发出。
#[derive(Debug, Default)]
struct LostCommitReply {
    inner: InMemory,
    stall_parts: bool,
}

impl std::fmt::Display for LostCommitReply {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "LostCommitReply({})", self.inner)
    }
}

#[async_trait::async_trait]
impl ObjectStore for LostCommitReply {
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
        Ok(Box::new(LostReplyUpload {
            inner: self.inner.put_multipart_opts(location, opts).await?,
            location: location.clone(),
            completed: AtomicBool::new(false),
            stall_parts: self.stall_parts,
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
struct LostReplyUpload {
    inner: Box<dyn MultipartUpload>,
    location: Path,
    completed: AtomicBool,
    stall_parts: bool,
}

#[async_trait::async_trait]
impl MultipartUpload for LostReplyUpload {
    fn put_part(&mut self, data: PutPayload) -> UploadPart {
        if self.stall_parts {
            return Box::pin(std::future::pending());
        }
        self.inner.put_part(data)
    }

    async fn complete(&mut self) -> Result<PutResult> {
        self.inner.complete().await?;
        self.completed.store(true, Ordering::SeqCst);
        std::future::pending::<Result<PutResult>>().await
    }

    async fn abort(&mut self) -> Result<()> {
        if self.completed.load(Ordering::SeqCst) {
            return Err(StoreError::NotFound {
                path: self.location.to_string(),
                source: "NoSuchUpload: the upload was already completed".into(),
            });
        }
        self.inner.abort().await
    }
}

#[tokio::test]
async fn an_upload_whose_commit_reply_is_lost_reports_an_unknown_outcome_and_a_quiet_abort() {
    let logs = Logs::default();
    let _logs = logs.install();
    let stores = ObjectStoreClient::new(Arc::new(LostCommitReply::default()))
        .with_timeout(Duration::from_millis(100));
    let key = Path::from("reports/late.csv");
    let mut writer = stores.writer(&key).await.unwrap();
    writer
        .write(Bytes::from_static(b"committed"))
        .await
        .unwrap();
    let error = writer.finish().await.unwrap_err();
    assert!(
        matches!(error, ObjectStoreError::CommitUnknown),
        "{error:?}"
    );
    assert!(!error.is_unavailable(), "{error:?}");
    let response = AppErr::from(error);
    assert_eq!(response.status(), StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(response.code(), Some("object_store_commit_unknown"));
    assert_eq!(response.class(), FailureClass::Indeterminate);
    assert_eq!(stores.get(&key).await.unwrap().as_ref(), b"committed");

    tokio::time::timeout(EVENT_LIMIT, async {
        while !logs.any(Level::DEBUG, ALREADY_GONE) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the background abort ends within EVENT_LIMIT");
    assert_eq!(logs.at(Level::WARN), Vec::<String>::new());
}

/// 超时时还在等分片，合并请求没有发出：对象一定不出现，按暂不可用 503 返回，不报结局未知。
#[tokio::test]
async fn an_upload_whose_parts_outlive_the_timeout_never_reaches_the_commit() {
    let store = LostCommitReply {
        stall_parts: true,
        ..LostCommitReply::default()
    };
    let stores = ObjectStoreClient::new(Arc::new(store)).with_timeout(Duration::from_millis(100));
    let key = Path::from("reports/stalled.csv");
    let mut writer = stores.writer(&key).await.unwrap();
    writer.write(Bytes::from_static(b"never")).await.unwrap();
    let error = writer.finish().await.unwrap_err();
    assert!(matches!(error, ObjectStoreError::TimedOut), "{error:?}");
    assert_eq!(
        AppErr::from(error).status(),
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(stores.head(&key).await.unwrap_err().is_not_found());
}
