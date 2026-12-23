use super::{opaque_token, LivecellRuntime, PageCell, RuntimeError};
use crate::store::rendered::{allows_direct_upload, allows_import, upload_context_of};
use crate::{UploadCtx, UploadedFile, Viewer};
use std::sync::Arc;

mod budget;
mod handler;
mod pending;
mod token;
mod validate;

pub use budget::UploadReservation;
use handler::Payload;
pub(super) use pending::PendingUploads;
pub use pending::UploadCredentials;
pub use token::UploadTokenKey;
use validate::{validate_result, validate_upload, verify};

/// 授权的用途。直传与转存另要求最近一次渲染为目标字段登记过。
#[derive(Clone, Copy)]
enum Grant {
    Upload,
    Direct,
    Import,
}

impl LivecellRuntime {
    pub async fn upload(
        &self,
        credentials: UploadCredentials,
        bytes: Vec<u8>,
        viewer: &Viewer,
    ) -> Result<UploadedFile, RuntimeError> {
        validate_upload(
            &credentials,
            bytes.len(),
            self.inner.config.max_upload_bytes,
        )?;
        let page = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&credentials.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        let context = self
            .verify_bounded(&page, &credentials, viewer, Grant::Upload)
            .await?;
        let uploaded = self
            .run_handler(&credentials, Payload::Bytes(bytes), viewer, context)
            .await?;
        if let Err(error) = self.recheck(&page, &credentials, viewer).await {
            let _ = self.upload_discard(uploaded, viewer).await;
            return Err(error);
        }
        Ok(uploaded)
    }

    /// 票据只在 commit 时一次性消费；读 body 失败、handler 失败或请求被取消的宿主必须显式归还，否则票据要等满载且超过 TTL 才让出 `max_pending_uploads` 名额。
    pub fn upload_release(&self, ticket: u64) {
        self.inner
            .pending_uploads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release(ticket);
    }

    /// 已写入存储、但浏览器没有拿到 200 的文件交回 handler 删除。结局计入指标快照，失败按窗口合并成一条 warn，调用方不必再逐条记录。
    pub async fn upload_discard(
        &self,
        file: UploadedFile,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        let handler = self
            .inner
            .upload_handler
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let token = file.token.clone();
        let result = match handler {
            Some(handler) => handler
                .discard(file, viewer.clone())
                .await
                .map_err(RuntimeError::Upload),
            None => Err(RuntimeError::UploadUnavailable),
        };
        let counters = &self.inner.counters;
        counters.record_discard(result.is_ok());
        if let Err(error) = &result {
            if let Some(suppressed) = counters.discard_warnings.admit() {
                tracing::warn!(
                    target: "kxed::livecell",
                    token = %token,
                    error = %error,
                    suppressed,
                    "Livecell upload discard failed"
                );
            }
        }
        result
    }

    /// handler 之前的凭据与页面路径授权校验：不符的不排进慢 page 的锁队列，等页锁超过 `command_timeout` 回 Busy，宿主据此回带 `Retry-After` 的 503。
    /// 不占每 page 的命令排队名额。直传与转存另要求最近一次渲染为这个字段登记过：未声明 `direct()`、
    /// 未开启 `import_images()`、禁用、只读或没渲染出来的字段拿不到对应授权。
    async fn verify_bounded(
        &self,
        page: &PageCell,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        grant: Grant,
    ) -> Result<UploadCtx, RuntimeError> {
        page.authorize(&credentials.connection, &credentials.csrf, viewer)?;
        self.authorize_page(page, viewer).await?;
        let state = self.lock_bounded(page, &credentials.page).await?;
        verify(&state, credentials, viewer)?;
        let rendered = match grant {
            Grant::Upload => true,
            Grant::Direct => allows_direct_upload(&state.collections, &credentials.field),
            Grant::Import => allows_import(&state.collections, &credentials.field),
        };
        if !rendered {
            return Err(RuntimeError::Forbidden);
        }
        let context = upload_context_of(&state.collections, page.route().0, &credentials.field);
        self.inner.touch_page(&state.session, &credentials.page)?;
        Ok(context)
    }

    /// handler 已经写完字节：判 404 会诱导重试并产生重复上传副作用，因此 handler 之后的 page 丢失独立成 UploadRaced。
    async fn recheck(
        &self,
        page: &Arc<PageCell>,
        credentials: &UploadCredentials,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        let registered = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&credentials.page)
            .is_some_and(|current| Arc::ptr_eq(current, page));
        if !registered {
            return Err(RuntimeError::UploadRaced);
        }
        let state = page.lock().await;
        if state.retired {
            return Err(RuntimeError::UploadRaced);
        }
        verify(&state, credentials, viewer)
    }

    /// 转发上传的第一段：owner 校验凭据并挂起票据，字节由接入节点本地接收。
    /// 票据只是取回句柄，不跨进程可验证。
    pub async fn upload_authorize(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
    ) -> Result<u64, RuntimeError> {
        self.authorize_ticket(credentials, viewer, size, None, Grant::Upload)
            .await
    }

    /// 直传授权的凭据校验：与 `upload_authorize` 相同，另要求字段声明了 `FileUpload::direct()`。
    /// 字节不经过本进程，票据只承载这段校验，`nonce` 用法同 `upload_authorize_with_nonce`。
    pub async fn upload_authorize_direct(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        nonce: Option<String>,
    ) -> Result<u64, RuntimeError> {
        self.authorize_ticket(credentials, viewer, 0, nonce, Grant::Direct)
            .await
    }

    /// 按地址转存的凭据校验：与 `upload_authorize` 相同，另要求最近一次渲染把字段登记为可转存
    /// （可编辑且开启 `RichText::import_images()`）。`nonce` 用法同 `upload_authorize_with_nonce`。
    pub async fn upload_authorize_import(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        nonce: Option<String>,
    ) -> Result<u64, RuntimeError> {
        self.authorize_ticket(credentials, viewer, 0, nonce, Grant::Import)
            .await
    }

    /// 转发上传的第一段：票据另以接入节点的 nonce 登记，回复在途丢失时接入节点按 `upload_release_nonce` 归还。
    pub async fn upload_authorize_with_nonce(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
        nonce: String,
    ) -> Result<u64, RuntimeError> {
        self.authorize_ticket(credentials, viewer, size, Some(nonce), Grant::Upload)
            .await
    }

    /// 接入节点为一次转发上传生成的票据键，与 page token 同样是 128 位随机数。
    pub fn upload_nonce(&self) -> Result<String, RuntimeError> {
        opaque_token().map_err(|_| RuntimeError::Entropy)
    }

    pub fn upload_release_nonce(&self, nonce: &str) {
        self.inner
            .pending_uploads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release_nonce(nonce);
    }

    async fn authorize_ticket(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
        nonce: Option<String>,
        grant: Grant,
    ) -> Result<u64, RuntimeError> {
        validate_upload(credentials, size, self.inner.config.max_upload_bytes)?;
        let page = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&credentials.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        self.verify_bounded(&page, credentials, viewer, grant)
            .await?;
        self.inner
            .pending_uploads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .issue(
                &page,
                credentials.clone(),
                nonce,
                self.inner.max_pending_uploads(),
                self.inner.config.max_pending_uploads_per_page,
            )
    }

    /// 转发上传的第三段：handler 写完字节后由接入节点持票据回 owner 二次校验。
    /// Weak::upgrade 加 Arc::ptr_eq 精确复刻本地路径的注册检查，不降级语义。
    /// 走到这里字节已写入存储：票据或 page 不在都是 UploadRaced，判 PageNotFound 会诱导重传。
    pub async fn upload_commit(
        &self,
        ticket: u64,
        uploaded: &UploadedFile,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        validate_result(uploaded)?;
        let entry = self
            .inner
            .pending_uploads
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take(ticket)
            .ok_or(RuntimeError::UploadRaced)?;
        let page = entry.page.upgrade().ok_or(RuntimeError::UploadRaced)?;
        self.recheck(&page, &entry.credentials, viewer).await
    }
}
