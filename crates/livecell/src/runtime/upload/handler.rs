//! 上传与转存的 handler 段：执行应用登记的函数，核对它交回的描述符并记录结局。

use super::validate::{validate_result, validate_upload};
use super::UploadCredentials;
use crate::runtime::counters::HandlerOutcome;
use crate::runtime::{LivecellRuntime, RuntimeError};
use crate::store::rendered::upload_context_of;
use crate::{ImportRequest, LiveErrorKind, UploadCtx, UploadRequest, UploadedFile, Viewer};

/// handler 段处理的内容：浏览器送来的字节，或要转存的地址。
pub(super) enum Payload {
    Bytes(Vec<u8>),
    Url(String),
}

impl LivecellRuntime {
    /// handler 返回描述符时字节已经写入存储：描述符不合法同样拿不到 200，必须交回 `on_discard`。
    pub(super) async fn run_handler(
        &self,
        credentials: &UploadCredentials,
        payload: Payload,
        viewer: &Viewer,
        context: UploadCtx,
    ) -> Result<UploadedFile, RuntimeError> {
        let handler = self
            .inner
            .upload_handler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(RuntimeError::UploadUnavailable)?;
        let started = std::time::Instant::now();
        let uploaded = match payload {
            Payload::Bytes(bytes) => {
                let request = UploadRequest {
                    page: credentials.page.clone(),
                    field: credentials.field.clone(),
                    name: credentials.name.clone(),
                    content_type: credentials.content_type.clone(),
                    bytes,
                    viewer: viewer.clone(),
                };
                handler.upload_with_context(request, context).await
            }
            Payload::Url(url) => {
                let request = ImportRequest {
                    page: credentials.page.clone(),
                    field: credentials.field.clone(),
                    url,
                    viewer: viewer.clone(),
                };
                handler
                    .import_with_context(request, context)
                    .await
                    .ok_or(RuntimeError::UploadUnavailable)?
            }
        };
        let nanos = u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX);
        let counters = &self.inner.counters;
        let uploaded = match uploaded {
            Ok(uploaded) => uploaded,
            Err(failure) if failure.kind() != LiveErrorKind::Unavailable => {
                counters.record_handler(HandlerOutcome::Failed, nanos);
                return Err(RuntimeError::Upload(failure));
            }
            Err(transient) => {
                counters.record_handler(HandlerOutcome::Unavailable, nanos);
                if let Some(suppressed) = counters.upload_warnings.admit() {
                    tracing::warn!(
                        target: "kxed::livecell",
                        error = %transient,
                        suppressed,
                        "Livecell upload storage is temporarily unavailable"
                    );
                }
                return Err(RuntimeError::Busy {
                    resource: "upload storage",
                });
            }
        };
        if let Err(error) = validate_result(&uploaded) {
            counters.record_handler(HandlerOutcome::Invalid, nanos);
            let _ = self.upload_discard(uploaded, viewer).await;
            return Err(error);
        }
        counters.record_handler(HandlerOutcome::Ok, nanos);
        Ok(uploaded)
    }

    /// 转发上传的第二段：接入节点只执行 handler 段，页凭据校验由 owner 的 authorize/commit 两段完成。
    /// handler 按合同写共享存储，任何节点执行等价，因此本方法不做本地页校验、也不 touch page。
    pub async fn upload_via_handler(
        &self,
        credentials: UploadCredentials,
        bytes: Vec<u8>,
        viewer: &Viewer,
    ) -> Result<UploadedFile, RuntimeError> {
        let context = self.resolve_upload_context(&credentials).await;
        self.upload_via_handler_with_context(credentials, bytes, viewer, context)
            .await
    }

    /// 显式携带 [`UploadCtx`] 的处理器执行入口（适用于跨节点转发上传场景）。
    pub async fn upload_via_handler_with_context(
        &self,
        credentials: UploadCredentials,
        bytes: Vec<u8>,
        viewer: &Viewer,
        context: UploadCtx,
    ) -> Result<UploadedFile, RuntimeError> {
        validate_upload(
            &credentials,
            bytes.len(),
            self.inner.config.max_upload_bytes,
        )?;
        self.run_handler(&credentials, Payload::Bytes(bytes), viewer, context)
            .await
    }

    /// 按地址转存的 handler 段，与 `upload_via_handler` 对应：凭据校验与二次校验由 `upload_authorize_import` 与 `upload_commit` 完成。
    pub async fn import_via_handler(
        &self,
        credentials: UploadCredentials,
        url: String,
        viewer: &Viewer,
    ) -> Result<UploadedFile, RuntimeError> {
        let context = self.resolve_upload_context(&credentials).await;
        validate_upload(&credentials, 0, self.inner.config.max_upload_bytes)?;
        self.run_handler(&credentials, Payload::Url(url), viewer, context)
            .await
    }

    async fn resolve_upload_context(&self, credentials: &UploadCredentials) -> UploadCtx {
        let page = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&credentials.page)
            .cloned();
        let Some(page) = page else {
            return UploadCtx::default();
        };
        let state = page.lock().await;
        upload_context_of(&state.collections, page.route().0, &credentials.field)
    }
}
