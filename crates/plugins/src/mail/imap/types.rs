use crate::mail::{InboundMail, MailError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tokio::sync::Notify;

/// `UIDVALIDITY` 变更错误文案中的稳定标记，供 [`is_uid_validity_changed`] 识别。
pub(crate) const UID_VALIDITY_CHANGED_MARKER: &str = "imap uid_validity changed";

/// `LIST` 返回的单个邮箱文件夹元数据。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailboxInfo {
    pub name: String,
    pub delimiter: Option<String>,
    pub attributes: Vec<String>,
}

/// `SELECT` / `EXAMINE` 返回的邮箱状态摘要。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MailboxStatus {
    pub uid_validity: Option<u32>,
    pub uid_next: Option<u32>,
    pub exists: u32,
    pub recent: u32,
}

/// 增量同步游标，记录上次已消费的 `UIDVALIDITY` 与最大 `UID`。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImapUidCursor {
    pub uid_validity: Option<u32>,
    pub last_uid: u32,
}

impl ImapUidCursor {
    pub fn initial() -> Self {
        Self::default()
    }

    pub fn new(uid_validity: Option<u32>, last_uid: u32) -> Self {
        Self {
            uid_validity,
            last_uid,
        }
    }
}

/// 单封已拉取并解析的 IMAP 邮件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImapFetchedMessage {
    pub uid: u32,
    pub flags: Vec<String>,
    pub size: usize,
    pub mail: InboundMail,
}

/// `fetch_since_uid` 返回的一批增量邮件与推进后的游标。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImapFetchBatch {
    pub status: MailboxStatus,
    pub messages: Vec<ImapFetchedMessage>,
    pub next_cursor: ImapUidCursor,
    pub has_more: bool,
}

/// `IDLE` 监听返回的单次事件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImapIdleEvent {
    /// 服务端推送邮箱状态变更（新邮件到达、删除或标记变化）。
    MailboxChanged {
        exists: Option<u32>,
        recent: Option<u32>,
        expunged: Option<u32>,
        raw: Option<String>,
    },
    /// 到达本轮 `IDLE` 超时窗口，调用方可按需重新发起 `IDLE`。
    Timeout,
    /// 调用方通过 [`ImapIdleCancel`] 主动优雅取消了 `IDLE`。
    Cancelled,
}

/// 供 `IDLE` 监听使用的轻量取消令牌，取消后客户端会向服务端发送 `DONE` 并优雅退出。
#[derive(Clone, Debug, Default)]
pub struct ImapIdleCancel {
    cancelled: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl ImapIdleCancel {
    pub fn new() -> Self {
        Self::default()
    }

    /// 触发取消并唤醒正在等待的 `IDLE` 任务。
    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            self.notify.notify_waiters();
        }
    }

    /// 是否已触发取消。
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub(crate) async fn cancelled(&self) {
        let notified = self.notify.notified();
        if self.is_cancelled() {
            return;
        }
        notified.await;
    }
}

/// 判断错误是否因邮箱 `UIDVALIDITY` 变更触发（调用方应重置游标并重新全量同步）。
pub fn is_uid_validity_changed(error: &MailError) -> bool {
    matches!(
        error,
        MailError::InvalidRequest { reason } if reason.contains(UID_VALIDITY_CHANGED_MARKER)
    )
}

pub(crate) fn check_uid_validity(
    mailbox: &str,
    cursor: ImapUidCursor,
    status: MailboxStatus,
) -> Result<(), MailError> {
    if let (Some(expected), Some(actual)) = (cursor.uid_validity, status.uid_validity) {
        if expected != actual {
            return Err(MailError::InvalidRequest {
                reason: format!(
                    "{UID_VALIDITY_CHANGED_MARKER} for mailbox {mailbox:?}: expected {expected}, got {actual}; reset cursor and resync"
                ),
            });
        }
    }
    Ok(())
}
