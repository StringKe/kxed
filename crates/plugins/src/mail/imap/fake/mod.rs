mod ops;

use crate::mail::imap::types::{ImapIdleEvent, MailboxStatus};
use crate::mail::MailError;
use parking_lot::Mutex;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;
use tokio::sync::Notify;

#[derive(Clone, Debug)]
pub(super) struct FakeMessage {
    pub(super) uid: u32,
    pub(super) flags: BTreeSet<String>,
    pub(super) raw: Vec<u8>,
}

#[derive(Clone, Debug)]
pub(super) struct FakeMailbox {
    pub(super) uid_validity: u32,
    pub(super) next_uid: u32,
    pub(super) messages: BTreeMap<u32, FakeMessage>,
}

impl FakeMailbox {
    pub(super) fn new(uid_validity: u32) -> Self {
        Self {
            uid_validity,
            next_uid: 1,
            messages: BTreeMap::new(),
        }
    }

    pub(super) fn status(&self) -> MailboxStatus {
        let recent = self
            .messages
            .values()
            .filter(|msg| msg.flags.contains("\\Recent"))
            .count() as u32;
        MailboxStatus {
            uid_validity: Some(self.uid_validity),
            uid_next: Some(self.next_uid),
            exists: self.messages.len() as u32,
            recent,
        }
    }
}

#[derive(Debug)]
pub(super) struct FakeState {
    pub(super) mailboxes: BTreeMap<String, FakeMailbox>,
    pub(super) pending_errors: VecDeque<MailError>,
    pub(super) idle_events: BTreeMap<String, VecDeque<ImapIdleEvent>>,
}

impl Default for FakeState {
    fn default() -> Self {
        let mut mailboxes = BTreeMap::new();
        mailboxes.insert("INBOX".to_owned(), FakeMailbox::new(1));
        Self {
            mailboxes,
            pending_errors: VecDeque::new(),
            idle_events: BTreeMap::new(),
        }
    }
}

/// 零网络内存 IMAP 邮箱替身，支持注入邮件、模拟 `UIDVALIDITY` 变更、`IDLE` 事件与错误注入。
#[derive(Clone, Debug, Default)]
pub struct ImapFake {
    pub(super) state: Arc<Mutex<FakeState>>,
    pub(super) idle_notify: Arc<Notify>,
}

impl ImapFake {
    pub fn new() -> Self {
        Self::default()
    }

    /// 创建或重置指定邮箱文件夹与 `UIDVALIDITY`。
    pub fn create_mailbox(&self, name: impl Into<String>, uid_validity: u32) {
        let mut state = self.state.lock();
        state
            .mailboxes
            .insert(name.into(), FakeMailbox::new(uid_validity));
    }

    /// 向指定邮箱注入一封原始 RFC 5322 邮件，返回分配的 `UID` 并唤醒等待中的 `IDLE`。
    pub fn inject_message(
        &self,
        mailbox: &str,
        raw_rfc5322: impl Into<Vec<u8>>,
        flags: &[&str],
    ) -> u32 {
        let mut state = self.state.lock();
        let folder = state
            .mailboxes
            .entry(mailbox.to_owned())
            .or_insert_with(|| FakeMailbox::new(1));
        let uid = folder.next_uid;
        folder.next_uid = folder.next_uid.saturating_add(1);
        let flag_set = flags.iter().map(|flag| (*flag).to_owned()).collect();
        folder.messages.insert(
            uid,
            FakeMessage {
                uid,
                flags: flag_set,
                raw: raw_rfc5322.into(),
            },
        );
        let exists = folder.messages.len() as u32;
        state
            .idle_events
            .entry(mailbox.to_owned())
            .or_default()
            .push_back(ImapIdleEvent::MailboxChanged {
                exists: Some(exists),
                recent: None,
                expunged: None,
                raw: Some(format!("* {exists} EXISTS")),
            });
        drop(state);
        self.idle_notify.notify_waiters();
        uid
    }

    /// 模拟服务端重建邮箱导致 `UIDVALIDITY` 变更。
    pub fn bump_uid_validity(&self, mailbox: &str, new_uid_validity: u32) {
        let mut state = self.state.lock();
        let folder = state
            .mailboxes
            .entry(mailbox.to_owned())
            .or_insert_with(|| FakeMailbox::new(new_uid_validity));
        folder.uid_validity = new_uid_validity;
    }

    /// 注入一条 `IDLE` 事件并唤醒正在等待该邮箱的监听任务。
    pub fn push_idle_event(&self, mailbox: &str, event: ImapIdleEvent) {
        let mut state = self.state.lock();
        state
            .idle_events
            .entry(mailbox.to_owned())
            .or_default()
            .push_back(event);
        drop(state);
        self.idle_notify.notify_waiters();
    }

    /// 注入下一次操作返回的错误，按 FIFO 顺序消费。
    pub fn fail_next(&self, error: MailError) {
        self.state.lock().pending_errors.push_back(error);
    }

    /// 读取指定邮箱当前全部邮件的 `(uid, flags, raw_bytes)` 快照用于测试断言。
    pub fn mailbox_messages(&self, mailbox: &str) -> Vec<(u32, Vec<String>, Vec<u8>)> {
        let state = self.state.lock();
        state
            .mailboxes
            .get(mailbox)
            .map(|folder| {
                folder
                    .messages
                    .values()
                    .map(|msg| {
                        (
                            msg.uid,
                            msg.flags.iter().cloned().collect(),
                            msg.raw.clone(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn take_injected_error(&self) -> Result<(), MailError> {
        if let Some(err) = self.state.lock().pending_errors.pop_front() {
            return Err(err);
        }
        Ok(())
    }

    pub(super) fn pop_idle_event(&self, mailbox: &str) -> Option<ImapIdleEvent> {
        self.state
            .lock()
            .idle_events
            .get_mut(mailbox)
            .and_then(VecDeque::pop_front)
    }
}
