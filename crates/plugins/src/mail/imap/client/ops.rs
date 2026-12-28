use crate::mail::MailError;
use crate::mail::imap::client::{ImapBackend, ImapClient};
use crate::mail::imap::error::map_imap_error;
use crate::mail::imap::metrics::{ImapOpMetricGuard, record_fetched_messages};
use crate::mail::imap::transport::{self, idle, ops};
use crate::mail::imap::types::{
    ImapFetchBatch, ImapFetchedMessage, ImapIdleCancel, ImapIdleEvent, ImapUidCursor, MailboxInfo,
    MailboxStatus,
};
use std::time::Duration;

impl ImapClient {
    /// 列出匹配的邮箱文件夹（常用 `list_mailboxes("", "*")`）。
    pub async fn list_mailboxes(
        &self,
        reference: &str,
        pattern: &str,
    ) -> Result<Vec<MailboxInfo>, MailError> {
        self.run_op(
            "list_mailboxes",
            |fake, _| fake.list_mailboxes(reference, pattern),
            |mut session, _| async move {
                let res = ops::list_mailboxes(&mut session, reference, pattern).await;
                (session, res)
            },
        )
        .await
    }

    /// 以读写方式选中邮箱并返回状态摘要。
    pub async fn select_mailbox(&self, mailbox: &str) -> Result<MailboxStatus, MailError> {
        self.select_or_examine(mailbox, false).await
    }

    /// 以只读方式检查邮箱并返回状态摘要（不改变 `\Seen` 标记）。
    pub async fn examine_mailbox(&self, mailbox: &str) -> Result<MailboxStatus, MailError> {
        self.select_or_examine(mailbox, true).await
    }

    async fn select_or_examine(
        &self,
        mailbox: &str,
        read_only: bool,
    ) -> Result<MailboxStatus, MailError> {
        let op = if read_only {
            "examine_mailbox"
        } else {
            "select_mailbox"
        };
        self.run_op(
            op,
            |fake, _| fake.select_or_examine(mailbox),
            |mut s, _| async move {
                let res = ops::select_mailbox(&mut s, mailbox, read_only).await;
                (s, res)
            },
        )
        .await
    }

    /// 按增量游标拉取指定邮箱的新邮件，自动检测 `UIDVALIDITY` 变更并按 `max_fetch_batch` 分批。
    pub async fn fetch_since_uid(
        &self,
        mailbox: &str,
        cursor: ImapUidCursor,
    ) -> Result<ImapFetchBatch, MailError> {
        let result = self
            .run_op(
                "fetch_since_uid",
                |fake, acc| {
                    fake.fetch_since_uid(
                        mailbox,
                        cursor,
                        acc.max_fetch_batch,
                        &acc.inbound_limits(),
                    )
                },
                |mut session, acc| async move {
                    let limits = acc.inbound_limits();
                    let res = ops::fetch_since_uid(
                        &mut session,
                        mailbox,
                        cursor,
                        acc.max_fetch_batch,
                        &limits,
                    )
                    .await;
                    (session, res)
                },
            )
            .await;
        if let Ok(batch) = &result {
            record_fetched_messages(batch.messages.len());
        }
        result
    }

    /// 在指定邮箱执行 `UID SEARCH`，返回升序排列的 `UID` 列表。
    pub async fn search(&self, mailbox: &str, query: &str) -> Result<Vec<u32>, MailError> {
        self.run_op(
            "search",
            |fake, _| fake.search(mailbox, query),
            |mut session, _| async move {
                let res = ops::search_uids(&mut session, mailbox, query).await;
                (session, res)
            },
        )
        .await
    }

    /// 拉取并解析单封指定 `UID` 的邮件（先按 `RFC822.SIZE` 检查大小上限，再拉取 `BODY.PEEK[]`）。
    pub async fn fetch_uid(
        &self,
        mailbox: &str,
        uid: u32,
    ) -> Result<ImapFetchedMessage, MailError> {
        let result = self
            .run_op(
                "fetch_uid",
                |fake, acc| fake.fetch_uid(mailbox, uid, &acc.inbound_limits()),
                |mut session, acc| async move {
                    let limits = acc.inbound_limits();
                    let res = ops::fetch_uid(&mut session, mailbox, uid, &limits).await;
                    (session, res)
                },
            )
            .await;
        if result.is_ok() {
            record_fetched_messages(1);
        }
        result
    }

    /// 设置或清除指定邮件的 `\Seen` 已读标记。
    pub async fn set_seen(&self, mailbox: &str, uid: u32, seen: bool) -> Result<(), MailError> {
        if seen {
            self.add_flags(mailbox, uid, &["\\Seen"]).await
        } else {
            self.remove_flags(mailbox, uid, &["\\Seen"]).await
        }
    }

    /// 为指定邮件追加 IMAP Flags。
    pub async fn add_flags(
        &self,
        mailbox: &str,
        uid: u32,
        flags: &[&str],
    ) -> Result<(), MailError> {
        self.mutate_flags("add_flags", mailbox, uid, flags, true)
            .await
    }

    /// 从指定邮件移除 IMAP Flags。
    pub async fn remove_flags(
        &self,
        mailbox: &str,
        uid: u32,
        flags: &[&str],
    ) -> Result<(), MailError> {
        self.mutate_flags("remove_flags", mailbox, uid, flags, false)
            .await
    }

    async fn mutate_flags(
        &self,
        op: &'static str,
        mailbox: &str,
        uid: u32,
        flags: &[&str],
        add: bool,
    ) -> Result<(), MailError> {
        self.run_op(
            op,
            |fake, _| fake.update_flags(mailbox, uid, flags, add),
            |mut s, _| async move {
                let res = ops::update_flags(&mut s, mailbox, uid, flags, add).await;
                (s, res)
            },
        )
        .await
    }

    /// 将指定 `UID` 邮件移动到目标文件夹（优先 `UID MOVE`，不支持时自动降级 `COPY + \Deleted + EXPUNGE`）。
    pub async fn move_uid(
        &self,
        mailbox: &str,
        uid: u32,
        destination: &str,
    ) -> Result<(), MailError> {
        self.run_op(
            "move_uid",
            |fake, _| fake.move_uid(mailbox, uid, destination),
            |mut session, _| async move {
                let res = ops::move_uid(&mut session, mailbox, uid, destination).await;
                (session, res)
            },
        )
        .await
    }

    /// 标记指定 `UID` 邮件为 `\Deleted` 并执行 `EXPUNGE` 永久删除。
    pub async fn delete_uid(&self, mailbox: &str, uid: u32) -> Result<(), MailError> {
        self.run_op(
            "delete_uid",
            |fake, _| fake.delete_uid(mailbox, uid),
            |mut session, _| async move {
                let res = ops::delete_uid(&mut session, mailbox, uid).await;
                (session, res)
            },
        )
        .await
    }

    /// 在指定邮箱上进入 `IDLE` 实时等待新邮件/变更事件，支持超时与 [`ImapIdleCancel`] 优雅取消。
    pub async fn idle(
        &self,
        mailbox: &str,
        timeout: Option<Duration>,
        cancel: Option<ImapIdleCancel>,
    ) -> Result<ImapIdleEvent, MailError> {
        let guard = ImapOpMetricGuard::start("idle");
        let window = timeout.unwrap_or(self.account().idle_timeout);
        let result = self.idle_within(mailbox, window, cancel).await;
        guard.finish_result(result)
    }

    /// `window` 只管等推送的时长，建连仍按 `connect_timeout`；两段都不超过调用方的总期限。
    async fn idle_within(
        &self,
        mailbox: &str,
        window: Duration,
        cancel: Option<ImapIdleCancel>,
    ) -> Result<ImapIdleEvent, MailError> {
        match &self.backend {
            ImapBackend::Fake { fake, .. } => {
                fake.idle(mailbox, self.apply_deadline(window)?, cancel)
                    .await
            }
            ImapBackend::Real(account) => {
                let connect_budget = self.apply_deadline(account.connect_timeout)?;
                let session = transport::open_session(account, connect_budget).await?;
                idle::idle_once(session, mailbox, self.apply_deadline(window)?, cancel).await
            }
        }
    }

    /// 发起一次建连、认证与 `NOOP` 连通性检查。
    pub async fn noop(&self) -> Result<(), MailError> {
        self.run_op(
            "noop",
            |fake, _| fake.noop(),
            |mut session, _| async move {
                let res = session
                    .run_command_and_check_ok("NOOP")
                    .await
                    .map_err(|err| map_imap_error("noop", err));
                (session, res)
            },
        )
        .await
    }
}
