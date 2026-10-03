use crate::runtime::{PageCell, RuntimeError};
use std::collections::HashMap;
use std::sync::{Arc, Weak};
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
    pub(super) page: Weak<PageCell>,
    pub(super) credentials: UploadCredentials,
    nonce: Option<String>,
    created_at: std::time::Instant,
}

#[derive(Default)]
pub(in crate::runtime) struct PendingUploads {
    next_ticket: u64,
    entries: HashMap<u64, PendingUpload>,
}

impl PendingUploads {
    /// 表满与单 page 超额都是暂时状态：票据随上传结束归还，回可重试的 Busy 而不是终局的 413。
    pub(in crate::runtime) fn issue(
        &mut self,
        page: &Arc<PageCell>,
        credentials: UploadCredentials,
        nonce: Option<String>,
        limit: usize,
        per_page: usize,
    ) -> Result<u64, RuntimeError> {
        let now = std::time::Instant::now();
        let owner = Arc::downgrade(page);
        if self.entries.len() >= limit || self.tickets_of(&owner) >= per_page {
            self.entries.retain(|_, entry| {
                entry.page.strong_count() > 0
                    && now.duration_since(entry.created_at) < PENDING_UPLOAD_TTL
            });
        }
        if self.entries.len() >= limit {
            return Err(RuntimeError::Busy {
                resource: "pending uploads",
            });
        }
        if self.tickets_of(&owner) >= per_page {
            return Err(RuntimeError::Busy {
                resource: "pending uploads per page",
            });
        }
        self.next_ticket = self.next_ticket.wrapping_add(1);
        let ticket = self.next_ticket;
        self.entries.insert(
            ticket,
            PendingUpload {
                page: owner,
                credentials,
                nonce,
                created_at: now,
            },
        );
        Ok(ticket)
    }

    fn tickets_of(&self, page: &Weak<PageCell>) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.page.ptr_eq(page))
            .count()
    }

    pub(in crate::runtime) fn take(&mut self, ticket: u64) -> Option<PendingUpload> {
        self.entries.remove(&ticket)
    }

    pub(in crate::runtime) fn release(&mut self, ticket: u64) {
        self.entries.remove(&ticket);
    }

    /// 表长受 `max_pending_uploads` 约束，归还只发生在失败路径，线性扫描即可。
    pub(in crate::runtime) fn release_nonce(&mut self, nonce: &str) {
        self.entries
            .retain(|_, entry| entry.nonce.as_deref() != Some(nonce));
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
