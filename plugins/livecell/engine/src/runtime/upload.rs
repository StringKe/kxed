use super::*;
use crate::{UploadRequest, UploadedFile};
use std::sync::Weak;
use std::time::Duration;

/// 挂起票据的生命周期。owner 只承诺在这段窗口内保留取回 page 的能力，
/// 超时未 commit 的票据连同凭据一起作废。
const PENDING_UPLOAD_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug)]
pub struct UploadCredentials {
    pub page: String,
    pub connection: String,
    pub csrf: String,
    pub revision: u64,
    pub field: String,
    pub name: String,
    pub content_type: String,
}

/// owner 侧挂起的上传凭据。存 Weak 而不是 Arc：page 被回收后 upgrade 失败
/// 即判 PageNotFound，票据不会把死 page 钉在内存里。
pub(super) struct PendingUpload {
    page: Weak<AsyncMutex<PageState>>,
    credentials: UploadCredentials,
    created_at: std::time::Instant,
}

#[derive(Default)]
pub(super) struct PendingUploads {
    next_ticket: u64,
    entries: HashMap<u64, PendingUpload>,
}

impl PendingUploads {
    pub(super) fn issue(
        &mut self,
        page: &Arc<AsyncMutex<PageState>>,
        credentials: UploadCredentials,
        limit: usize,
    ) -> Result<u64, RuntimeError> {
        let now = std::time::Instant::now();
        self.entries
            .retain(|_, entry| now.duration_since(entry.created_at) < PENDING_UPLOAD_TTL);
        if self.entries.len() >= limit {
            return Err(RuntimeError::ResourceLimit {
                resource: "pending uploads",
                limit,
            });
        }
        self.next_ticket = self.next_ticket.wrapping_add(1);
        let ticket = self.next_ticket;
        self.entries.insert(
            ticket,
            PendingUpload {
                page: Arc::downgrade(page),
                credentials,
                created_at: now,
            },
        );
        Ok(ticket)
    }

    pub(super) fn take(&mut self, ticket: u64) -> Option<PendingUpload> {
        let entry = self.entries.remove(&ticket)?;
        (entry.created_at.elapsed() < PENDING_UPLOAD_TTL).then_some(entry)
    }

    pub(super) fn release(&mut self, ticket: u64) {
        self.entries.remove(&ticket);
    }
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
        let handler = self
            .inner
            .upload_handler
            .lock()
            .expect("Livecell upload handler")
            .clone()
            .ok_or(RuntimeError::UploadUnavailable)?;
        let uploaded = handler
            .upload(UploadRequest {
                page: credentials.page.clone(),
                field: credentials.field.clone(),
                name: credentials.name.clone(),
                content_type: credentials.content_type.clone(),
                bytes,
                viewer: viewer.clone(),
            })
            .await
            .map_err(RuntimeError::Upload)?;
        let uploaded = self
            .accept_result(uploaded, &credentials.page, viewer)
            .await?;
        if let Err(error) = self.recheck(&page, &credentials, viewer).await {
            self.discard_logged(uploaded, &credentials.page, viewer)
                .await;
            return Err(error);
        }
        Ok(uploaded)
    }

    /// handler 返回描述符时字节已经写入存储：描述符不合法同样拿不到 200，必须交回 `on_discard`。
    async fn accept_result(
        &self,
        uploaded: UploadedFile,
        page: &str,
        viewer: &Viewer,
    ) -> Result<UploadedFile, RuntimeError> {
        if let Err(error) = validate_result(&uploaded) {
            self.discard_logged(uploaded, page, viewer).await;
            return Err(error);
        }
        Ok(uploaded)
    }

    async fn discard_logged(&self, uploaded: UploadedFile, page: &str, viewer: &Viewer) {
        if let Err(discard) = self.upload_discard(uploaded, viewer).await {
            tracing::warn!(page = %page, error = %discard, "Livecell upload discard failed");
        }
    }

    /// 票据只在 commit 时一次性消费；读 body 失败、handler 失败或请求被取消的
    /// 宿主必须显式归还，否则票据要占满 TTL 才让出 `max_pending_uploads` 名额。
    pub fn upload_release(&self, ticket: u64) {
        self.inner
            .pending_uploads
            .lock()
            .expect("Livecell pending uploads")
            .release(ticket);
    }

    /// 已写入存储、但浏览器没有拿到 200 的文件交回 handler 删除。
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
            .clone()
            .ok_or(RuntimeError::UploadUnavailable)?;
        handler
            .discard(file, viewer.clone())
            .await
            .map_err(RuntimeError::Upload)
    }

    /// handler 已经写完字节：判 404 会诱导重试并产生重复上传副作用，
    /// 因此 handler 之后的 page 丢失独立成 UploadRaced。
    async fn recheck(
        &self,
        page: &Arc<AsyncMutex<PageState>>,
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
        let handler = self
            .inner
            .upload_handler
            .lock()
            .expect("Livecell upload handler")
            .clone()
            .ok_or(RuntimeError::UploadUnavailable)?;
        let uploaded = handler
            .upload(UploadRequest {
                page: credentials.page.clone(),
                field: credentials.field.clone(),
                name: credentials.name.clone(),
                content_type: credentials.content_type.clone(),
                bytes,
                viewer: viewer.clone(),
            })
            .await
            .map_err(RuntimeError::Upload)?;
        self.accept_result(uploaded, &credentials.page, viewer)
            .await
    }

    /// 转发上传的第一段：owner 校验凭据并挂起票据，字节由接入节点本地接收。
    /// 票据只是取回句柄，不跨进程可验证。
    pub async fn upload_authorize(
        &self,
        credentials: &UploadCredentials,
        viewer: &Viewer,
        size: usize,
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
            .issue(&page, credentials.clone(), self.inner.max_pending_uploads())
    }

    /// 转发上传的第三段：handler 写完字节后由接入节点持票据回 owner 二次校验。
    /// Weak::upgrade 加 Arc::ptr_eq 精确复刻本地路径的注册检查，不降级语义。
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
            .ok_or(RuntimeError::PageNotFound)?;
        let page = entry.page.upgrade().ok_or(RuntimeError::PageNotFound)?;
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
