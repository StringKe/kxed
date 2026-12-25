//! multipart 上传的文件一步写进对象存储：[`FilePartStore::store`] 边读边写。单次上传至多占约 40 MiB：至多 4 片在途与 1 片缓冲，各 8 MiB，先读的 8 MiB head 写入时并入分片；并发上传的合计受句柄的写缓冲额度约束，设了 `FileRule::max_bytes` 时准入额度按 `min(max_bytes, 40 MiB)` 取。
//! 读取失败、超出 `FileRule::max_bytes` 或请求被丢弃时放弃已写的分片，对象不会出现。

use crate::object_store::{ObjectStoreClient, ObjectStoreError, ObjectWriter};
use bytes::Bytes;
use kxed_core::{AppErr, FilePart};
use object_store::path::Path;
use object_store::{PutPayload, PutResult};
use std::future::Future;

/// 不足一个分片的文件用一次 PUT 写入：对象原子出现，中途失败时存储里不留分片。
const SINGLE_PUT_BYTES: u64 = 8 * 1024 * 1024;

/// [`FilePartStore::store`] 写好的对象。`mime` 是按内容判定的类型，对象本身不带 `Content-Type`，下发时由应用按 `mime` 设置响应头。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StoredFile {
    pub path: Path,
    pub size: u64,
    pub mime: &'static str,
    pub e_tag: Option<String>,
    pub version: Option<String>,
}

impl StoredFile {
    fn written(mut self, put: PutResult) -> Self {
        self.e_tag = put.e_tag;
        self.version = put.version;
        self
    }
}

/// 把 `Multipart::next_part` 取到的文件写进对象存储。
pub trait FilePartStore {
    /// 读完文件并写到 `path`，同名对象被覆盖。`path` 用服务端生成的 key，不要取自 `file_name()`。
    /// 读取的错误原样返回（超出 `max_bytes` 是 413 `file_too_large`，中途断连是 400 `invalid_body`），存储的错误按 [`ObjectStoreError`] 转换（暂不可用是 503 `object_store_unavailable`）；出错时对象不会出现。
    /// ```
    /// use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
    /// use kxed_plugins::object_store::{AppCtxObjectStore, FilePartStore, ObjectPath};
    ///
    /// async fn avatar(ctx: AppCtx, mut form: Multipart) -> Result<String, AppErr> {
    ///     let rule = FileRule::new().max_bytes(5 << 20).mime(&["image/png", "image/jpeg"]).max_fields(1);
    ///     let stores = ctx.object_store()?;
    ///     while let Some(part) = form.next_part(&rule).await? {
    ///         if let FormPart::File(file) = part {
    ///             let stored = file.store(&stores, &ObjectPath::from("avatars/42")).await?;
    ///             return Ok(format!("{} {}", stored.mime, stored.size));
    ///         }
    ///     }
    ///     Err(AppErr::bad_request("file is required"))
    /// }
    /// # let _ = kxed_core::http::Router::<()>::new().route("/", kxed_core::http::post(avatar));
    /// ```
    fn store(
        self,
        stores: &ObjectStoreClient,
        path: &Path,
    ) -> impl Future<Output = Result<StoredFile, AppErr>> + Send;
}

impl FilePartStore for FilePart<'_> {
    async fn store(
        mut self,
        stores: &ObjectStoreClient,
        path: &Path,
    ) -> Result<StoredFile, AppErr> {
        let mut stored = StoredFile {
            path: path.clone(),
            size: 0,
            mime: self.mime(),
            e_tag: None,
            version: None,
        };
        let mut head = Vec::new();
        while stored.size < SINGLE_PUT_BYTES {
            let Some(chunk) = self.chunk().await? else {
                let payload: PutPayload = head.into_iter().collect();
                return Ok(stored.written(stores.put(path, payload).await?));
            };
            stored.size += chunk.len() as u64;
            head.push(chunk);
        }
        let mut upload = Upload(None);
        let writer = upload.0.insert(match self.max_bytes() {
            Some(max_bytes) => stores.writer_bounded(path, max_bytes).await?,
            None => stores.writer(path).await?,
        });
        match copy(writer, head, &mut self).await {
            Ok(rest) => {
                stored.size += rest;
                Ok(stored.written(upload.finish().await?))
            }
            Err(error) => {
                upload.abort().await;
                Err(error)
            }
        }
    }
}

/// 返回 `head` 之后新读到的字节数。
async fn copy(
    writer: &mut ObjectWriter,
    head: Vec<Bytes>,
    file: &mut FilePart<'_>,
) -> Result<u64, AppErr> {
    for chunk in head {
        writer.write(chunk).await?;
    }
    let mut rest = 0;
    while let Some(chunk) = file.chunk().await? {
        rest += chunk.len() as u64;
        writer.write(chunk).await?;
    }
    Ok(rest)
}

/// 进行中的分片上传。请求被丢弃（客户端断开导致 handler 的 future 停止 poll）时无法 await，由 Drop 起后台任务 abort；`finish` 与 `abort` 取走 writer 后 Drop 无额外操作。
struct Upload(Option<ObjectWriter>);

impl Upload {
    async fn finish(mut self) -> Result<PutResult, ObjectStoreError> {
        let writer = self
            .0
            .take()
            .expect("the writer is held until finish or abort");
        writer.finish().await
    }

    async fn abort(mut self) {
        if let Some(writer) = self.0.take() {
            discard(writer).await;
        }
    }
}

impl Drop for Upload {
    fn drop(&mut self) {
        let Some(writer) = self.0.take() else {
            return;
        };
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(discard(writer));
        }
    }
}

/// abort 失败不改变这次上传的结论，只留日志；留下的分片由 bucket 生命周期规则回收。
async fn discard(writer: ObjectWriter) {
    if let Err(error) = writer.abort().await {
        tracing::warn!(
            %error,
            "object_store: aborting an unfinished upload failed; its parts stay in the bucket \
             until an AbortIncompleteMultipartUpload lifecycle rule removes them"
        );
    }
}
