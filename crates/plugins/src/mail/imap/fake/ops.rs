use crate::mail::imap::fake::{FakeMessage, ImapFake};
use crate::mail::imap::types::{
    check_uid_validity, ImapFetchBatch, ImapFetchedMessage, ImapIdleCancel, ImapIdleEvent,
    ImapUidCursor, MailboxInfo, MailboxStatus,
};
use crate::mail::{InboundMail, InboundMailLimits, MailError};
use std::time::Duration;

impl ImapFake {
    pub(crate) fn list_mailboxes(
        &self,
        _reference: &str,
        pattern: &str,
    ) -> Result<Vec<MailboxInfo>, MailError> {
        self.take_injected_error()?;
        let state = self.state.lock();
        let all = pattern.is_empty() || pattern == "*" || pattern == "%";
        let out = state
            .mailboxes
            .keys()
            .filter(|name| all || name.as_str() == pattern)
            .map(|name| MailboxInfo {
                name: name.clone(),
                delimiter: Some("/".to_owned()),
                attributes: Vec::new(),
            })
            .collect();
        Ok(out)
    }

    pub(crate) fn select_or_examine(&self, mailbox: &str) -> Result<MailboxStatus, MailError> {
        self.take_injected_error()?;
        let state = self.state.lock();
        let folder = state
            .mailboxes
            .get(mailbox)
            .ok_or_else(|| MailError::Rejected {
                status: None,
                reason: format!("imap mailbox {mailbox:?} does not exist"),
            })?;
        Ok(folder.status())
    }

    pub(crate) fn search(&self, mailbox: &str, query: &str) -> Result<Vec<u32>, MailError> {
        self.take_injected_error()?;
        let state = self.state.lock();
        let folder = state
            .mailboxes
            .get(mailbox)
            .ok_or_else(|| MailError::Rejected {
                status: None,
                reason: format!("imap mailbox {mailbox:?} does not exist"),
            })?;
        let upper = query.trim().to_ascii_uppercase();
        let uids = folder
            .messages
            .values()
            .filter(|msg| match upper.as_str() {
                "" | "ALL" => true,
                "UNSEEN" => !msg.flags.contains("\\Seen"),
                "SEEN" => msg.flags.contains("\\Seen"),
                "FLAGGED" => msg.flags.contains("\\Flagged"),
                _ => true,
            })
            .map(|msg| msg.uid)
            .collect();
        Ok(uids)
    }

    pub(crate) fn fetch_uid(
        &self,
        mailbox: &str,
        uid: u32,
        limits: &InboundMailLimits,
    ) -> Result<ImapFetchedMessage, MailError> {
        self.take_injected_error()?;
        let msg = {
            let state = self.state.lock();
            let folder = state
                .mailboxes
                .get(mailbox)
                .ok_or_else(|| MailError::Rejected {
                    status: None,
                    reason: format!("imap mailbox {mailbox:?} does not exist"),
                })?;
            folder
                .messages
                .get(&uid)
                .cloned()
                .ok_or_else(|| MailError::InvalidRequest {
                    reason: format!("imap message uid {uid} not found in mailbox {mailbox:?}"),
                })?
        };
        parse_fake_message(&msg, limits)
    }

    pub(crate) fn fetch_since_uid(
        &self,
        mailbox: &str,
        cursor: ImapUidCursor,
        max_fetch_batch: usize,
        limits: &InboundMailLimits,
    ) -> Result<ImapFetchBatch, MailError> {
        self.take_injected_error()?;
        let (status, raw_msgs, has_more) = {
            let state = self.state.lock();
            let folder = state
                .mailboxes
                .get(mailbox)
                .ok_or_else(|| MailError::Rejected {
                    status: None,
                    reason: format!("imap mailbox {mailbox:?} does not exist"),
                })?;
            let status = folder.status();
            check_uid_validity(mailbox, cursor, status)?;
            let mut matching: Vec<FakeMessage> = folder
                .messages
                .range((cursor.last_uid.saturating_add(1))..)
                .map(|(_, msg)| msg.clone())
                .collect();
            let has_more = matching.len() > max_fetch_batch;
            matching.truncate(max_fetch_batch);
            (status, matching, has_more)
        };
        let mut messages = Vec::with_capacity(raw_msgs.len());
        let mut last_uid = cursor.last_uid;
        for msg in &raw_msgs {
            messages.push(parse_fake_message(msg, limits)?);
            last_uid = msg.uid;
        }
        Ok(ImapFetchBatch {
            status,
            messages,
            next_cursor: ImapUidCursor::new(status.uid_validity, last_uid),
            has_more,
        })
    }

    pub(crate) fn update_flags(
        &self,
        mailbox: &str,
        uid: u32,
        flags: &[&str],
        add: bool,
    ) -> Result<(), MailError> {
        self.take_injected_error()?;
        let mut state = self.state.lock();
        let folder = state
            .mailboxes
            .get_mut(mailbox)
            .ok_or_else(|| MailError::Rejected {
                status: None,
                reason: format!("imap mailbox {mailbox:?} does not exist"),
            })?;
        let msg = folder
            .messages
            .get_mut(&uid)
            .ok_or_else(|| MailError::InvalidRequest {
                reason: format!("imap message uid {uid} not found in mailbox {mailbox:?}"),
            })?;
        for flag in flags {
            if add {
                msg.flags.insert((*flag).to_owned());
            } else {
                msg.flags.remove(*flag);
            }
        }
        Ok(())
    }

    pub(crate) fn move_uid(
        &self,
        mailbox: &str,
        uid: u32,
        destination: &str,
    ) -> Result<(), MailError> {
        self.take_injected_error()?;
        let mut state = self.state.lock();
        if !state.mailboxes.contains_key(destination) {
            return Err(MailError::Rejected {
                status: None,
                reason: format!("imap destination mailbox {destination:?} does not exist"),
            });
        }
        let msg = state
            .mailboxes
            .get_mut(mailbox)
            .ok_or_else(|| MailError::Rejected {
                status: None,
                reason: format!("imap mailbox {mailbox:?} does not exist"),
            })?
            .messages
            .remove(&uid)
            .ok_or_else(|| MailError::InvalidRequest {
                reason: format!("imap message uid {uid} not found in mailbox {mailbox:?}"),
            })?;
        let dest = state.mailboxes.get_mut(destination).expect("checked above");
        let new_uid = dest.next_uid;
        dest.next_uid = dest.next_uid.saturating_add(1);
        dest.messages.insert(
            new_uid,
            FakeMessage {
                uid: new_uid,
                flags: msg.flags,
                raw: msg.raw,
            },
        );
        Ok(())
    }

    pub(crate) fn delete_uid(&self, mailbox: &str, uid: u32) -> Result<(), MailError> {
        self.take_injected_error()?;
        let mut state = self.state.lock();
        let folder = state
            .mailboxes
            .get_mut(mailbox)
            .ok_or_else(|| MailError::Rejected {
                status: None,
                reason: format!("imap mailbox {mailbox:?} does not exist"),
            })?;
        folder
            .messages
            .remove(&uid)
            .ok_or_else(|| MailError::InvalidRequest {
                reason: format!("imap message uid {uid} not found in mailbox {mailbox:?}"),
            })?;
        Ok(())
    }

    pub(crate) async fn idle(
        &self,
        mailbox: &str,
        timeout: Duration,
        cancel: Option<ImapIdleCancel>,
    ) -> Result<ImapIdleEvent, MailError> {
        self.take_injected_error()?;
        let _ = self.select_or_examine(mailbox)?;
        if let Some(event) = self.pop_idle_event(mailbox) {
            return Ok(event);
        }
        let notified = self.idle_notify.notified();
        tokio::pin!(notified);
        let sleep = tokio::time::sleep(timeout);
        tokio::pin!(sleep);
        match cancel {
            Some(token) => {
                tokio::select! {
                    _ = token.cancelled() => Ok(ImapIdleEvent::Cancelled),
                    _ = &mut sleep => Ok(ImapIdleEvent::Timeout),
                    _ = &mut notified => Ok(self.pop_idle_event(mailbox).unwrap_or(ImapIdleEvent::Timeout)),
                }
            }
            None => {
                tokio::select! {
                    _ = &mut sleep => Ok(ImapIdleEvent::Timeout),
                    _ = &mut notified => Ok(self.pop_idle_event(mailbox).unwrap_or(ImapIdleEvent::Timeout)),
                }
            }
        }
    }

    pub(crate) fn noop(&self) -> Result<(), MailError> {
        self.take_injected_error()
    }
}

fn parse_fake_message(
    msg: &FakeMessage,
    limits: &InboundMailLimits,
) -> Result<ImapFetchedMessage, MailError> {
    if msg.raw.len() > limits.max_message_bytes {
        return Err(MailError::InvalidRequest {
            reason: format!(
                "imap message uid {} size ({} bytes) exceeds max_message_bytes ({} bytes)",
                msg.uid,
                msg.raw.len(),
                limits.max_message_bytes
            ),
        });
    }
    let mail = InboundMail::parse_with_limits(&msg.raw, limits)?;
    Ok(ImapFetchedMessage {
        uid: msg.uid,
        flags: msg.flags.iter().cloned().collect(),
        size: msg.raw.len(),
        mail,
    })
}
