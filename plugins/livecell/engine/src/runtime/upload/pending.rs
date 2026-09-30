use super::*;
use std::sync::Weak;
use std::time::Duration;

/// 票据的保底寿命：只有名额满载时才淘汰超过它或 page 已回收的票据。宿主在
/// 每条退出路径都显式归还票据，TTL 只回收归还丢失的条目，慢速 body 与慢
/// handler 不会因为计时到期而在字节写完之后被判失效。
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

/// owner 侧挂起的上传凭据。存 Weak 而不是 Arc：票据不会把死 page 钉在内存里，
/// page 被回收后 commit 判 UploadRaced。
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
        if self.entries.len() >= limit {
            self.entries.retain(|_, entry| {
                entry.page.strong_count() > 0
                    && now.duration_since(entry.created_at) < PENDING_UPLOAD_TTL
            });
        }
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
        self.entries.remove(&ticket)
    }

    pub(in crate::runtime) fn release(&mut self, ticket: u64) {
        self.entries.remove(&ticket);
    }

    #[cfg(test)]
    pub(in crate::runtime) fn backdate(&mut self, ticket: u64, age: Duration) {
        if let Some(entry) = self.entries.get_mut(&ticket) {
            entry.created_at = entry
                .created_at
                .checked_sub(age)
                .unwrap_or(entry.created_at);
        }
    }
}
