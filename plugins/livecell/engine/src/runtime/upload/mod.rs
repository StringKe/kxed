use super::counters::HandlerOutcome;
use super::*;
use crate::{UploadError, UploadRequest, UploadedFile};

mod budget;
mod pending;

pub use budget::UploadReservation;
pub(super) use pending::PendingUploads;
pub use pending::UploadCredentials;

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
            .lock()
            .expect("Livecell pages")
            .get(&credentials.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        {
            let state = page.lock().await;
            verify(&state, &credentials, viewer)?;
            self.inner.touch_page(&state.session, &credentials.page)?;
        }
        let uploaded = self.run_handler(&credentials, bytes, viewer).await?;
        if let Err(error) = self.recheck(&page, &credentials, viewer).await {
            let _ = self.upload_discard(uploaded, viewer).await;
            return Err(error);
        }
        Ok(uploaded)
    }

    /// handler 返回描述符时字节已经写入存储：描述符不合法同样拿不到 200，必须交回 `on_discard`。
    async fn run_handler(
        &self,
        credentials: &UploadCredentials,
        bytes: Vec<u8>,
        viewer: &Viewer,
    ) -> Result<UploadedFile, RuntimeError> {
        let handler = self
            .inner
            .upload_handler
            .lock()
            .expect("Livecell upload handler")
            .clone()
            .ok_or(RuntimeError::UploadUnavailable)?;
        let started = std::time::Instant::now();
        let uploaded = handler
            .upload(UploadRequest {
                page: credentials.page.clone(),
                field: credentials.field.clone(),
                name: credentials.name.clone(),
                content_type: credentials.content_type.clone(),
                bytes,
                viewer: viewer.clone(),
            })
            .await;
        let micros = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let counters = &self.inner.counters;
        let uploaded = match uploaded {
            Ok(uploaded) => uploaded,
            Err(UploadError::Failed(detail)) => {
                counters.record_handler(HandlerOutcome::Failed, micros);
                return Err(RuntimeError::Upload(detail));
            }
            Err(transient) => {
                counters.record_handler(HandlerOutcome::Unavailable, micros);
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
            counters.record_handler(HandlerOutcome::Invalid, micros);
            let _ = self.upload_discard(uploaded, viewer).await;
            return Err(error);
        }
        counters.record_handler(HandlerOutcome::Ok, micros);
        Ok(uploaded)
    }

    /// 票据只在 commit 时一次性消费；读 body 失败、handler 失败或请求被取消的
    /// 宿主必须显式归还，否则票据要等满载且超过 TTL 才让出 `max_pending_uploads` 名额。
    pub fn upload_release(&self, ticket: u64) {
        self.inner
            .pending_uploads
            .lock()
            .expect("Livecell pending uploads")
            .release(ticket);
    }

    /// 已写入存储、但浏览器没有拿到 200 的文件交回 handler 删除。结局计入 stats，
    /// 失败按窗口合并成一条 warn，调用方不必再逐条记录。
    pub async fn upload_discard(
        &self,
        file: UploadedFile,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        let handler = self
            .inner
            .upload_handler
            .lock()
            .expect("Livecell upload handler")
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

    /// handler 已经写完字节：判 404 会诱导重试并产生重复上传副作用，
    /// 因此 handler 之后的 page 丢失独立成 UploadRaced。
    async fn recheck(
        &self,
        page: &Arc<PageCell>,
        credentials: &UploadCredentials,
        viewer: &Viewer,
    ) -> Result<(), RuntimeError> {
        let registered = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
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

    /// 转发上传的第二段：接入节点只执行 handler 段，页凭据校验由 owner 的
    /// authorize/commit 两段完成。handler 按合同写共享存储，任何节点执行等价，
    /// 因此本方法不做本地页校验、也不 touch page。
    pub async fn upload_via_handler(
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
        self.run_handler(&credentials, bytes, viewer).await
    }

    /// 转发上传的第一段：owner 校验凭据并挂起票据，字节由接入节点本地接收。
    /// 票据只是取回句柄，不跨进程可验证。
    pub async fn upload_authorize(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
    ) -> Result<u64, RuntimeError> {
        self.authorize_ticket(credentials, viewer, size, None).await
    }

    /// 转发上传的第一段：票据另以接入节点的 nonce 登记，回复在途丢失时接入节点按
    /// `upload_release_nonce` 归还。
    pub async fn upload_authorize_with_nonce(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
        nonce: String,
    ) -> Result<u64, RuntimeError> {
        self.authorize_ticket(credentials, viewer, size, Some(nonce))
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
            .expect("Livecell pending uploads")
            .release_nonce(nonce);
    }

    async fn authorize_ticket(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
        nonce: Option<String>,
    ) -> Result<u64, RuntimeError> {
        validate_upload(credentials, size, self.inner.config.max_upload_bytes)?;
        let page = self
            .inner
            .pages
            .lock()
            .expect("Livecell pages")
            .get(&credentials.page)
            .cloned()
            .ok_or(RuntimeError::PageNotFound)?;
        {
            let state = page.lock().await;
            verify(&state, credentials, viewer)?;
            self.inner.touch_page(&state.session, &credentials.page)?;
        }
        self.inner
            .pending_uploads
            .lock()
            .expect("Livecell pending uploads")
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
            .expect("Livecell pending uploads")
            .take(ticket)
            .ok_or(RuntimeError::UploadRaced)?;
        let page = entry.page.upgrade().ok_or(RuntimeError::UploadRaced)?;
        self.recheck(&page, &entry.credentials, viewer).await
    }
}

fn verify(
    state: &PageState,
    credentials: &UploadCredentials,
    viewer: &Viewer,
) -> Result<(), RuntimeError> {
    state.ensure_live()?;
    if state.connection != credentials.connection
        || state.csrf != credentials.csrf
        || &state.viewer != viewer
    {
        return Err(RuntimeError::Unauthorized);
    }
    if state.revision != credentials.revision {
        return Err(RuntimeError::Revision {
            expected: state.revision,
            actual: credentials.revision,
        });
    }
    Ok(())
}

fn validate_upload(
    credentials: &UploadCredentials,
    size: usize,
    limit: usize,
) -> Result<(), RuntimeError> {
    if size > limit {
        return Err(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit,
        });
    }
    if credentials.field.is_empty()
        || credentials.field.len() > 512
        || credentials.name.is_empty()
        || credentials.name.len() > 1024
        || credentials.content_type.len() > 255
        || credentials
            .field
            .bytes()
            .any(|byte| byte.is_ascii_control())
        || credentials.name.bytes().any(|byte| byte.is_ascii_control())
        || credentials
            .content_type
            .bytes()
            .any(|byte| byte.is_ascii_control())
    {
        return Err(RuntimeError::InvalidUpload);
    }
    Ok(())
}

fn validate_result(uploaded: &UploadedFile) -> Result<(), RuntimeError> {
    if uploaded.token.is_empty()
        || uploaded.token.len() > 4096
        || uploaded.name.is_empty()
        || uploaded.name.len() > 1024
        || uploaded.content_type.len() > 255
        || uploaded.token.bytes().any(|byte| byte.is_ascii_control())
    {
        return Err(RuntimeError::InvalidUpload);
    }
    Ok(())
}
