use super::*;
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
pub(in crate::runtime) struct PendingUpload {
    pub(super) page: Weak<AsyncMutex<PageState>>,
    pub(super) credentials: UploadCredentials,
    created_at: std::time::Instant,
}

#[derive(Default)]
pub(in crate::runtime) struct PendingUploads {
    next_ticket: u64,
    entries: HashMap<u64, PendingUpload>,
}

impl PendingUploads {
    pub(in crate::runtime) fn issue(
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

    pub(in crate::runtime) fn take(&mut self, ticket: u64) -> Option<PendingUpload> {
        let entry = self.entries.remove(&ticket)?;
        (entry.created_at.elapsed() < PENDING_UPLOAD_TTL).then_some(entry)
    }

    pub(in crate::runtime) fn release(&mut self, ticket: u64) {
        self.entries.remove(&ticket);
    }
}
