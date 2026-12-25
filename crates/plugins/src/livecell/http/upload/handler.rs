//! 上传 handler 的执行面：handler 在登记进 plugin task group 的独立 task 里跑完，请求被取消（安全超时、客户端断开）时写下的文件仍交回 `on_discard`。

use super::cleanup::WrittenSlot;
use crate::livecell::forward::Admission;
use crate::livecell::{as_viewer, runtime_error_response};
use futures_util::FutureExt;
use kxed_core::http::extract::Request;
use kxed_core::http::response::Response;
use kxed_core::plugin::{PluginResult, PluginTasks};
use kxed_livecell::{
    LivecellRuntime, RuntimeError, UploadCredentials, UploadReservation, UploadedFile, Viewer,
};
use std::panic::AssertUnwindSafe;

/// 转存请求的 JSON 只装一个地址。
pub(super) const MAX_IMPORT_BODY_BYTES: usize = 32 * 1024;

/// handler 段处理的内容：上传的字节，或要转存的地址。
pub(super) enum Payload {
    Bytes(Vec<u8>),
    Url(String),
}

pub(super) struct HandlerRun {
    pub(super) credentials: UploadCredentials,
    pub(super) payload: Payload,
    /// 字节预留与在途名额随 handler 留存到结束：请求先断开时 body 仍在 handler 手里，卡住的 handler 至多占满 max_in_flight_uploads，不占满命令共用的 task group。
    pub(super) reservation: UploadReservation,
    pub(super) written: WrittenSlot,
}

/// 读 body 前先按申报大小预留进程级字节预算与在途名额，不足回可重试的 503。
/// 读 body 上限取申报值而非 max_upload_bytes，且读完长度必须与申报一致，防止小申报大实传绕过容量与凭据校验。
pub(super) async fn receive(
    runtime: &LivecellRuntime,
    request: Request,
    declared: usize,
    admission: Option<Admission>,
) -> Result<(Vec<u8>, UploadReservation), Box<Response>> {
    let reservation = runtime
        .upload_reserve(declared)
        .map_err(|error| Box::new(runtime_error_response(error)))?;
    drop(admission);
    let bytes = kxed_core::http::body::to_bytes(request.into_body(), declared)
        .await
        .map_err(|_| {
            Box::new(runtime_error_response(RuntimeError::ResourceLimit {
                resource: "upload_bytes",
                limit: declared,
            }))
        })?;
    if bytes.len() != declared {
        return Err(Box::new(runtime_error_response(
            RuntimeError::InvalidUpload,
        )));
    }
    Ok((Vec::from(bytes), reservation))
}

/// 转存请求体 `{"url": "..."}` 里的地址。
pub(super) fn import_url(body: &[u8]) -> Result<String, Box<Response>> {
    #[derive(serde::Deserialize)]
    struct Import {
        url: String,
    }
    serde_json::from_slice::<Import>(body)
        .map(|import| import.url)
        .map_err(|_| Box::new(runtime_error_response(RuntimeError::InvalidUpload)))
}

pub(super) async fn run_handler(
    runtime: &LivecellRuntime,
    tasks: &PluginTasks,
    viewer: &Viewer,
    run: HandlerRun,
) -> Result<UploadedFile, RuntimeError> {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let runtime = runtime.clone();
    let viewer = viewer.clone();
    let work = async move {
        let HandlerRun {
            credentials,
            payload,
            reservation,
            written,
        } = run;
        let handled = as_viewer(&runtime, &viewer, async {
            match payload {
                Payload::Bytes(bytes) => {
                    runtime
                        .upload_via_handler(credentials, bytes, &viewer)
                        .await
                }
                Payload::Url(url) => runtime.import_via_handler(credentials, url, &viewer).await,
            }
        });
        let outcome = AssertUnwindSafe(handled).catch_unwind().await;
        if let Ok(Ok(file)) = &outcome
            && let Some(orphan) = written.adopt(file)
        {
            let _ = as_viewer(&runtime, &viewer, runtime.upload_discard(orphan, &viewer)).await;
        }
        // 在途名额覆盖到孤儿删除结束：存储挂起时卡在删除上的 task 同样受 max_in_flight_uploads 约束。
        drop(reservation);
        if let Err(Err(_panic)) = sender.send(outcome) {
            tracing::error!(target: "kxed::livecell", "livecell upload handler panicked after its request ended");
        }
        let finished: PluginResult = Ok(());
        finished
    };
    // task group 满额或已停止接纳时 handler 尚未开始：回可重试的 Busy，字节预留随 future 一起释放。
    if tasks.spawn("livecell-upload-handler", work).is_err() {
        return Err(RuntimeError::Busy {
            resource: "plugin task group",
        });
    }
    match receiver.await {
        Ok(Ok(result)) => result,
        Ok(Err(panic)) => std::panic::resume_unwind(panic),
        // 停机中止时 handler 可能已写出文件：不能当作执行前被拒让浏览器重传。
        Err(_) => Err(RuntimeError::Interrupted),
    }
}
