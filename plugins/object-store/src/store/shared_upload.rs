//! `WriteMultipart::finish` 与 `abort` 消费自身，调用方的 `timeout` 取消它们后就没有句柄再清理服务端的分片上传。
//! 这里让 `WriteMultipart` 和写句柄共用同一个底层上传，超时后由后台任务继续 abort。

use object_store::{MultipartUpload, PutPayload, PutResult, UploadPart};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Mutex;

pub(super) type Remote = Arc<Mutex<Box<dyn MultipartUpload>>>;

/// 合并请求是否已经发起：`finish` 超时前还在等分片时没有合并，对象一定不出现。
pub(super) type Committing = Arc<AtomicBool>;

#[derive(Debug)]
pub(super) struct Shared(Remote, Committing);

impl Shared {
    pub(super) fn new(upload: Box<dyn MultipartUpload>) -> (Self, Remote, Committing) {
        let remote = Arc::new(Mutex::new(upload));
        let committing = Committing::default();
        (Self(remote.clone(), committing.clone()), remote, committing)
    }
}

#[async_trait::async_trait]
impl MultipartUpload for Shared {
    fn put_part(&mut self, data: PutPayload) -> UploadPart {
        match self.0.try_lock() {
            Ok(mut upload) => upload.put_part(data),
            Err(_) => Box::pin(async {
                Err(object_store::Error::Generic {
                    store: "ObjectWriter",
                    source: "the multipart upload is being finished or aborted".into(),
                })
            }),
        }
    }

    async fn complete(&mut self) -> object_store::Result<PutResult> {
        let mut upload = self.0.lock().await;
        self.1.store(true, Ordering::SeqCst);
        upload.complete().await
    }

    async fn abort(&mut self) -> object_store::Result<()> {
        self.0.lock().await.abort().await
    }
}

/// 存储不可达时调用方已经放弃等待，清理在后台按客户端的重试策略继续，恢复后服务端不留未完成的分片上传。
pub(super) fn abort_in_background(remote: Remote) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return;
    };
    runtime.spawn(async move {
        match remote.lock().await.abort().await {
            Ok(()) => {}
            // S3 对已合并或已放弃的上传回 404 NoSuchUpload：合并超时之后这说明对象已经生效，没有分片可清。
            Err(object_store::Error::NotFound { .. }) => {
                tracing::debug!("object_store: the timed-out multipart upload was already completed or aborted");
            }
            Err(error) => {
                tracing::warn!(%error, "object_store: aborting a timed-out multipart upload failed; its parts stay in the bucket until a lifecycle rule removes them");
            }
        }
    });
}
