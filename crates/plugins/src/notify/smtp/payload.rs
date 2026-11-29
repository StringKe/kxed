use crate::mail::{MailAttachment, MailError};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// 兼容单字符串 `"a@example.com"` 与数组 `["a@example.com", "b@example.com"]` 的收件人列表。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
enum RecipientList {
    Single(String),
    Many(Vec<String>),
}

impl Default for RecipientList {
    fn default() -> Self {
        Self::Many(Vec::new())
    }
}

impl RecipientList {
    fn push(&mut self, value: String) {
        let mut items = std::mem::take(self).into_vec();
        items.push(value);
        *self = Self::Many(items);
    }

    fn into_vec(self) -> Vec<String> {
        match self {
            Self::Single(item) => vec![item],
            Self::Many(items) => items,
        }
    }
}

/// Outbox JSON 中的附件条目：优先通过 `object-store` 键引用大附件，避免占满 16 KiB Outbox 正文上限。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmtpChannelAttachment {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disk: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub filename: String,
    pub content_type: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_cid: Option<String>,
}

impl SmtpChannelAttachment {
    /// 构造指向对象存储的附件引用（推荐用于报表、PDF 等大文件）。
    pub fn object_store(
        disk: Option<String>,
        key: impl Into<String>,
        filename: impl Into<String>,
        content_type: impl Into<String>,
    ) -> Self {
        Self {
            disk,
            key: Some(key.into()),
            text: None,
            filename: filename.into(),
            content_type: content_type.into(),
            inline_cid: None,
        }
    }

    /// 构造小型内联文本附件。
    pub fn text(
        filename: impl Into<String>,
        content_type: impl Into<String>,
        text: impl Into<String>,
    ) -> Self {
        Self {
            disk: None,
            key: None,
            text: Some(text.into()),
            filename: filename.into(),
            content_type: content_type.into(),
            inline_cid: None,
        }
    }

    pub(super) fn into_mail_attachment(self) -> Result<MailAttachment, MailError> {
        let mut attachment = match (self.key, self.text) {
            (Some(key), None) => {
                object_store_attachment(self.disk, key, self.filename, self.content_type)?
            }
            (None, Some(text)) => {
                MailAttachment::bytes(self.filename, self.content_type, text.into_bytes())
            }
            _ => {
                return Err(MailError::InvalidRequest {
                    reason: "smtp channel attachment must set exactly one of `key` or `text`"
                        .to_owned(),
                });
            }
        };
        if let Some(cid) = self.inline_cid {
            attachment = attachment.inline_cid(cid);
        }
        Ok(attachment)
    }
}

/// `SmtpChannel` 从 `Notification::to_channel` 消费的标准 JSON 载荷；业务侧可直接构造并调用 [`Self::to_value`]。
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SmtpChannelMessage {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    from: Option<String>,
    to: RecipientList,
    #[serde(default)]
    cc: RecipientList,
    #[serde(default)]
    bcc: RecipientList,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    reply_to: Option<String>,
    subject: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    html: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    template_context: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    attachments: Vec<SmtpChannelAttachment>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    headers: BTreeMap<String, String>,
}

pub(super) struct PayloadParts {
    pub(super) from: Option<String>,
    pub(super) to: Vec<String>,
    pub(super) cc: Vec<String>,
    pub(super) bcc: Vec<String>,
    pub(super) reply_to: Option<String>,
    pub(super) subject: String,
    pub(super) text: Option<String>,
    pub(super) html: Option<String>,
    pub(super) template: Option<String>,
    pub(super) template_context: Option<Value>,
    pub(super) attachments: Vec<SmtpChannelAttachment>,
    pub(super) headers: BTreeMap<String, String>,
}

impl SmtpChannelMessage {
    pub fn new(to: impl Into<String>, subject: impl Into<String>) -> Self {
        Self {
            to: RecipientList::Many(vec![to.into()]),
            subject: subject.into(),
            ..Self::default()
        }
    }

    pub fn from(mut self, address: impl Into<String>) -> Self {
        self.from = Some(address.into());
        self
    }

    pub fn to(mut self, address: impl Into<String>) -> Self {
        self.to.push(address.into());
        self
    }

    pub fn cc(mut self, address: impl Into<String>) -> Self {
        self.cc.push(address.into());
        self
    }

    pub fn bcc(mut self, address: impl Into<String>) -> Self {
        self.bcc.push(address.into());
        self
    }

    pub fn reply_to(mut self, address: impl Into<String>) -> Self {
        self.reply_to = Some(address.into());
        self
    }

    pub fn text(mut self, body: impl Into<String>) -> Self {
        self.text = Some(body.into());
        self
    }

    pub fn html(mut self, body: impl Into<String>) -> Self {
        self.html = Some(body.into());
        self
    }

    pub fn template(mut self, name: impl Into<String>, context: Value) -> Self {
        self.template = Some(name.into());
        self.template_context = Some(context);
        self
    }

    pub fn attachment(mut self, attachment: SmtpChannelAttachment) -> Self {
        self.attachments.push(attachment);
        self
    }

    pub fn message_id(mut self, id: impl Into<String>) -> Self {
        self.message_id = Some(id.into());
        self
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.insert(name.into(), value.into());
        self
    }

    /// 编码为 `serde_json::Value`，供 `Notification::to_channel` 直接返回。
    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).expect("SmtpChannelMessage is always JSON serializable")
    }

    pub(super) fn explicit_from(&self) -> Option<&str> {
        self.from.as_deref()
    }

    pub(super) fn explicit_message_id(&self) -> Option<&str> {
        self.message_id.as_deref()
    }

    pub(super) fn into_parts(self) -> PayloadParts {
        PayloadParts {
            from: self.from,
            to: self.to.into_vec(),
            cc: self.cc.into_vec(),
            bcc: self.bcc.into_vec(),
            reply_to: self.reply_to,
            subject: self.subject,
            text: self.text,
            html: self.html,
            template: self.template,
            template_context: self.template_context,
            attachments: self.attachments,
            headers: self.headers,
        }
    }
}

#[cfg(feature = "object-store")]
fn object_store_attachment(
    disk: Option<String>,
    key: String,
    filename: String,
    content_type: String,
) -> Result<MailAttachment, MailError> {
    Ok(MailAttachment::from_object_store(
        disk,
        key,
        filename,
        content_type,
    ))
}

#[cfg(not(feature = "object-store"))]
fn object_store_attachment(
    _disk: Option<String>,
    _key: String,
    _filename: String,
    _content_type: String,
) -> Result<MailAttachment, MailError> {
    Err(MailError::InvalidRequest {
        reason: "object-store feature is required for object-store mail attachments".to_owned(),
    })
}
