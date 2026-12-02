use crate::mail::pop3::{Pop3MessageInfo, Pop3Stat, Pop3UidlEntry};
use crate::mail::MailError;
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;

#[derive(Clone, Debug)]
struct FakeMessage {
    uid: String,
    raw: Bytes,
    deleted: bool,
}

#[derive(Debug, Default)]
struct Inner {
    messages: Vec<FakeMessage>,
    failures: VecDeque<MailError>,
    always_fail: Option<MailError>,
}

/// 零网络 POP3 内存测试替身，完整模拟 `STAT`/`UIDL`/`LIST`/`TOP`/`RETR`/`DELE`/`RSET`/`NOOP`/`QUIT` 与故障注入。
/// `clone` 共享同一份邮箱状态与故障队列。
#[derive(Clone, Debug, Default)]
pub struct Pop3Fake {
    inner: Arc<Mutex<Inner>>,
}

impl Pop3Fake {
    pub fn new() -> Self {
        Self::default()
    }

    /// 向内存邮箱追加一封原始 RFC 5322 邮件及其服务端唯一 ID（`UIDL`）。
    pub fn push_raw(&self, uid: impl Into<String>, raw: impl Into<Bytes>) -> &Self {
        self.inner.lock().messages.push(FakeMessage {
            uid: uid.into(),
            raw: raw.into(),
            deleted: false,
        });
        self
    }

    /// 向内存邮箱追加一封简单的纯文本 RFC 5322 邮件，便于快速编写单元测试。
    pub fn push_simple(
        &self,
        uid: impl Into<String>,
        from: &str,
        to: &str,
        subject: &str,
        body: &str,
    ) -> &Self {
        let raw = format!(
            "From: {from}\r\nTo: {to}\r\nSubject: {subject}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}"
        );
        self.push_raw(uid, Bytes::from(raw))
    }

    /// 为下一次 POP3 操作注入单次故障（FIFO 队列）。
    pub fn fail_next(&self, error: MailError) -> &Self {
        self.inner.lock().failures.push_back(error);
        self
    }

    /// 持续返回同一故障直至传入 `None` 清除；优先消耗 [`Self::fail_next`] 队列中的单次故障。
    pub fn fail_always(&self, error: Option<MailError>) -> &Self {
        self.inner.lock().always_fail = error;
        self
    }

    /// 返回当前邮箱中尚未被标记删除的全部邮件 UID 列表。
    pub fn remaining_uids(&self) -> Vec<String> {
        self.inner
            .lock()
            .messages
            .iter()
            .filter(|msg| !msg.deleted)
            .map(|msg| msg.uid.clone())
            .collect()
    }

    /// 返回当前会话已标记删除、尚未 `QUIT` 提交或 `RSET` 撤销的邮件数。
    pub fn pending_delete_count(&self) -> usize {
        self.inner
            .lock()
            .messages
            .iter()
            .filter(|msg| msg.deleted)
            .count()
    }

    /// 清空全部邮件（保留尚未消耗的故障队列）。
    pub fn clear(&self) {
        self.inner.lock().messages.clear();
    }

    fn take_injected_error(inner: &mut Inner) -> Result<(), MailError> {
        if let Some(error) = inner.failures.pop_front() {
            return Err(error);
        }
        if let Some(error) = inner.always_fail.clone() {
            return Err(error);
        }
        Ok(())
    }

    fn get_message(inner: &Inner, msg_num: usize) -> Result<&FakeMessage, MailError> {
        if msg_num == 0 {
            return Err(MailError::invalid_request(
                "pop3 message number starts at 1",
            ));
        }
        match inner.messages.get(msg_num - 1) {
            Some(msg) if !msg.deleted => Ok(msg),
            _ => Err(MailError::Rejected {
                status: None,
                reason: format!("-ERR no such message: {msg_num}"),
            }),
        }
    }

    pub(crate) fn stat(&self) -> Result<Pop3Stat, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        let (mut message_count, mut total_bytes) = (0usize, 0usize);
        for msg in &inner.messages {
            if !msg.deleted {
                message_count += 1;
                total_bytes += msg.raw.len();
            }
        }
        Ok(Pop3Stat {
            message_count,
            total_bytes,
        })
    }

    pub(crate) fn uidl(&self) -> Result<Vec<Pop3UidlEntry>, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        Ok(inner
            .messages
            .iter()
            .enumerate()
            .filter(|(_, msg)| !msg.deleted)
            .map(|(idx, msg)| Pop3UidlEntry {
                number: idx + 1,
                uid: msg.uid.clone(),
            })
            .collect())
    }

    pub(crate) fn uidl_one(&self, msg_num: usize) -> Result<Pop3UidlEntry, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        let msg = Self::get_message(&inner, msg_num)?;
        Ok(Pop3UidlEntry {
            number: msg_num,
            uid: msg.uid.clone(),
        })
    }

    pub(crate) fn list(&self) -> Result<Vec<Pop3MessageInfo>, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        Ok(inner
            .messages
            .iter()
            .enumerate()
            .filter(|(_, msg)| !msg.deleted)
            .map(|(idx, msg)| Pop3MessageInfo {
                number: idx + 1,
                size: msg.raw.len(),
            })
            .collect())
    }

    pub(crate) fn list_one(&self, msg_num: usize) -> Result<Pop3MessageInfo, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        let msg = Self::get_message(&inner, msg_num)?;
        Ok(Pop3MessageInfo {
            number: msg_num,
            size: msg.raw.len(),
        })
    }

    pub(crate) fn top(&self, msg_num: usize, lines: usize) -> Result<Bytes, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        let msg = Self::get_message(&inner, msg_num)?;
        Ok(extract_top(&msg.raw, lines))
    }

    pub(crate) fn retrieve_raw(&self, msg_num: usize) -> Result<Bytes, MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        let msg = Self::get_message(&inner, msg_num)?;
        Ok(msg.raw.clone())
    }

    pub(crate) fn delete(&self, msg_num: usize) -> Result<(), MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        if msg_num == 0 {
            return Err(MailError::invalid_request(
                "pop3 message number starts at 1",
            ));
        }
        match inner.messages.get_mut(msg_num - 1) {
            Some(msg) if !msg.deleted => {
                msg.deleted = true;
                Ok(())
            }
            _ => Err(MailError::Rejected {
                status: None,
                reason: format!("-ERR no such message: {msg_num}"),
            }),
        }
    }

    pub(crate) fn reset(&self) -> Result<(), MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        for msg in &mut inner.messages {
            msg.deleted = false;
        }
        Ok(())
    }

    pub(crate) fn noop(&self) -> Result<(), MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)
    }

    pub(crate) fn quit(&self) -> Result<(), MailError> {
        let mut inner = self.inner.lock();
        Self::take_injected_error(&mut inner)?;
        inner.messages.retain(|msg| !msg.deleted);
        Ok(())
    }
}

fn extract_top(raw: &[u8], body_lines: usize) -> Bytes {
    let text = String::from_utf8_lossy(raw);
    let split = text
        .find("\r\n\r\n")
        .map(|pos| (pos, 4usize))
        .or_else(|| text.find("\n\n").map(|pos| (pos, 2usize)));
    let Some((header_end, sep_len)) = split else {
        return Bytes::copy_from_slice(raw);
    };
    let headers = &text[..header_end + sep_len];
    if body_lines == 0 {
        return Bytes::from(headers.to_owned());
    }
    let body = &text[header_end + sep_len..];
    let mut out = String::from(headers);
    for (idx, line) in body.lines().take(body_lines).enumerate() {
        if idx > 0 {
            out.push_str("\r\n");
        }
        out.push_str(line);
    }
    Bytes::from(out)
}
