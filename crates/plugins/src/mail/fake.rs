use crate::mail::attachment::ResolvedAttachment;
use crate::mail::message::PreparedMail;
use crate::mail::{MailAddress, MailError};
use bytes::Bytes;
use parking_lot::Mutex;
use std::collections::VecDeque;
use std::sync::Arc;

/// `MailFake` 捕获的一份已解析附件内容（内存字节与对象存储流式拉取结果统一呈现）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedAttachment {
    filename: String,
    content_type: String,
    inline_content_id: Option<String>,
    bytes: Bytes,
}

impl RecordedAttachment {
    pub(crate) fn from_resolved(item: &ResolvedAttachment) -> Self {
        Self {
            filename: item.filename.clone(),
            content_type: item.content_type.clone(),
            inline_content_id: item.inline_content_id.clone(),
            bytes: item.bytes.clone(),
        }
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    pub fn inline_content_id(&self) -> Option<&str> {
        self.inline_content_id.as_deref()
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// `MailFake` 捕获的一次出站邮件记录；包含解析后的地址、正文、附件、自定义 Header 与投递结局。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordedMail {
    from: MailAddress,
    to: Vec<MailAddress>,
    cc: Vec<MailAddress>,
    bcc: Vec<MailAddress>,
    reply_to: Option<MailAddress>,
    subject: String,
    text: Option<String>,
    html: Option<String>,
    message_id: Option<String>,
    headers: Vec<(String, String)>,
    attachments: Vec<RecordedAttachment>,
    error: Option<MailError>,
}

impl RecordedMail {
    pub(crate) fn from_prepared(prepared: &PreparedMail, error: Option<MailError>) -> Self {
        Self {
            from: prepared.from.clone(),
            to: prepared.to.clone(),
            cc: prepared.cc.clone(),
            bcc: prepared.bcc.clone(),
            reply_to: prepared.reply_to.clone(),
            subject: prepared.subject.clone(),
            text: prepared.text.clone(),
            html: prepared.html.clone(),
            message_id: prepared.message_id.clone(),
            headers: prepared.headers.clone(),
            attachments: prepared
                .attachments
                .iter()
                .map(RecordedAttachment::from_resolved)
                .collect(),
            error,
        }
    }

    pub fn from(&self) -> &MailAddress {
        &self.from
    }

    pub fn to(&self) -> &[MailAddress] {
        &self.to
    }

    pub fn cc(&self) -> &[MailAddress] {
        &self.cc
    }

    pub fn bcc(&self) -> &[MailAddress] {
        &self.bcc
    }

    pub fn reply_to(&self) -> Option<&MailAddress> {
        self.reply_to.as_ref()
    }

    pub fn subject(&self) -> &str {
        &self.subject
    }

    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    pub fn html(&self) -> Option<&str> {
        self.html.as_deref()
    }

    pub fn message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    pub fn attachments(&self) -> &[RecordedAttachment] {
        &self.attachments
    }

    pub fn error(&self) -> Option<&MailError> {
        self.error.as_ref()
    }

    pub fn is_delivered(&self) -> bool {
        self.error.is_none()
    }

    /// 匹配 `to`、`cc` 或 `bcc` 中任意收件人地址（忽略大小写）。
    pub fn has_recipient(&self, address: &str) -> bool {
        self.to
            .iter()
            .chain(&self.cc)
            .chain(&self.bcc)
            .any(|recipient| recipient.address().eq_ignore_ascii_case(address))
    }
}

/// 邮件测试替身：通过 `MailPlugin::fake(fake.clone())` 或 `Mailer::fake(&fake)` 拦截全部出站邮件，支持断言与按次故障注入。
/// `clone` 共享同一份故障队列与捕获记录。
#[derive(Clone, Debug, Default)]
pub struct MailFake {
    inner: Arc<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    attempts: Mutex<Vec<RecordedMail>>,
    failures: Mutex<VecDeque<MailError>>,
    always_fail: Mutex<Option<MailError>>,
}

impl MailFake {
    pub fn new() -> Self {
        Self::default()
    }

    /// 为下一次进入传输层的发信注入指定故障（先进先出队列），便于测试 4xx 退避重试与 5xx 死信分类。
    pub fn fail_next(&self, error: MailError) -> &Self {
        self.inner.failures.lock().push_back(error);
        self
    }

    /// 持续返回同一故障直至传入 `None` 清除；优先消耗 [`Self::fail_next`] 队列中的单次故障。
    pub fn fail_always(&self, error: Option<MailError>) -> &Self {
        *self.inner.always_fail.lock() = error;
        self
    }

    /// 返回全部成功送达的邮件（不含被故障注入拒绝的尝试）。
    pub fn sent(&self) -> Vec<RecordedMail> {
        self.inner
            .attempts
            .lock()
            .iter()
            .filter(|mail| mail.is_delivered())
            .cloned()
            .collect()
    }

    /// 返回全部到达传输层的发信尝试（含被故障注入拒绝的尝试），可用于校验重试时的 `Message-ID` 幂等性。
    pub fn attempts(&self) -> Vec<RecordedMail> {
        self.inner.attempts.lock().clone()
    }

    /// 清空已捕获的邮件与尝试记录（不影响尚未消耗的故障队列）。
    pub fn clear(&self) {
        self.inner.attempts.lock().clear();
    }

    #[track_caller]
    pub fn assert_sent_to(&self, address: &str) {
        let sent = self.sent();
        assert!(
            sent.iter().any(|mail| mail.has_recipient(address)),
            "no sent mail addressed to {address:?}; sent: {sent:#?}"
        );
    }

    #[track_caller]
    pub fn assert_sent(&self, matches: impl Fn(&RecordedMail) -> bool) {
        let sent = self.sent();
        assert!(
            sent.iter().any(matches),
            "no recorded mail matches predicate; sent: {sent:#?}"
        );
    }

    #[track_caller]
    pub fn assert_not_sent(&self, matches: impl Fn(&RecordedMail) -> bool) {
        let sent = self.sent();
        assert!(
            !sent.iter().any(matches),
            "a recorded mail unexpectedly matched predicate; sent: {sent:#?}"
        );
    }

    #[track_caller]
    pub fn assert_sent_count(&self, count: usize) {
        let sent = self.sent();
        assert_eq!(sent.len(), count, "sent: {sent:#?}");
    }

    #[track_caller]
    pub fn assert_nothing_sent(&self) {
        self.assert_sent_count(0);
    }

    pub(crate) fn deliver(&self, prepared: &PreparedMail) -> Result<(), MailError> {
        let next_error = self
            .inner
            .failures
            .lock()
            .pop_front()
            .or_else(|| self.inner.always_fail.lock().clone());
        let recorded = RecordedMail::from_prepared(prepared, next_error.clone());
        self.inner.attempts.lock().push(recorded);
        match next_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}
