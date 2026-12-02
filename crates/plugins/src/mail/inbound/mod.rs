use crate::mail::{MailAddress, MailError};
use bytes::Bytes;
use mail_parser::{AddressList, MessageParser, MessagePart, PartId, PartKind, TextList};
use std::collections::HashSet;

#[cfg(feature = "object-store")]
mod store;
#[cfg(test)]
mod tests;

/// 默认单封入站原始邮件体最大字节数（25 MiB）。
pub const DEFAULT_MAX_INBOUND_MESSAGE_BYTES: usize = 25 * 1024 * 1024;
/// 默认单封入站邮件解码后附件总大小上限（20 MiB）。
pub const DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES: usize = 20 * 1024 * 1024;
/// 默认单封入站邮件允许的最大附件与内联资源总数。
pub const DEFAULT_MAX_INBOUND_ATTACHMENTS: usize = 100;

/// 入站邮件解析的防炸弹体积与数量上限。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InboundMailLimits {
    /// 原始 RFC 5322 字节流上限，超限即拒绝解析。
    pub max_message_bytes: usize,
    /// 所有附件与内联资源解码后的累计字节上限。
    pub max_attachment_bytes: usize,
    /// 附件与内联资源条目总数上限。
    pub max_attachments: usize,
}

impl Default for InboundMailLimits {
    fn default() -> Self {
        Self {
            max_message_bytes: DEFAULT_MAX_INBOUND_MESSAGE_BYTES,
            max_attachment_bytes: DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES,
            max_attachments: DEFAULT_MAX_INBOUND_ATTACHMENTS,
        }
    }
}

impl InboundMailLimits {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn with_max_message_bytes(mut self, limit: usize) -> Self {
        self.max_message_bytes = limit;
        self
    }

    #[must_use]
    pub fn with_max_attachment_bytes(mut self, limit: usize) -> Self {
        self.max_attachment_bytes = limit;
        self
    }

    #[must_use]
    pub fn with_max_attachments(mut self, limit: usize) -> Self {
        self.max_attachments = limit;
        self
    }
}

/// 解析后的入站普通附件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundAttachment {
    pub filename: Option<String>,
    pub content_type: String,
    pub content_id: Option<String>,
    pub data: Bytes,
}

/// 解析后的 HTML 内联资源（如 `<img src="cid:...">` 引用的图片）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundInlineAsset {
    pub content_id: String,
    pub filename: Option<String>,
    pub content_type: String,
    pub data: Bytes,
}

/// 从 RFC 5322 / MIME 原始字节解析出的统一入站邮件模型，供 IMAP 与 POP3 共享。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InboundMail {
    pub message_id: Option<String>,
    pub subject: Option<String>,
    pub from: Vec<MailAddress>,
    pub to: Vec<MailAddress>,
    pub cc: Vec<MailAddress>,
    pub reply_to: Vec<MailAddress>,
    pub date_rfc3339: Option<String>,
    pub date_timestamp: Option<i64>,
    pub in_reply_to: Vec<String>,
    pub references: Vec<String>,
    pub text_body: Option<String>,
    pub html_body: Option<String>,
    pub attachments: Vec<InboundAttachment>,
    pub inline_assets: Vec<InboundInlineAsset>,
    pub raw_size: usize,
}

impl InboundMail {
    /// 以默认防炸弹上限解析原始 RFC 5322 邮件字节。
    pub fn parse(raw: &[u8]) -> Result<Self, MailError> {
        Self::parse_with_limits(raw, &InboundMailLimits::default())
    }

    /// 按指定 [`InboundMailLimits`] 解析原始 RFC 5322 邮件字节，支持常见字符集转 UTF-8 与附件提取。
    pub fn parse_with_limits(raw: &[u8], limits: &InboundMailLimits) -> Result<Self, MailError> {
        if raw.len() > limits.max_message_bytes {
            return Err(MailError::invalid_request(format!(
                "inbound mail size ({} bytes) exceeds max_message_bytes ({} bytes)",
                raw.len(),
                limits.max_message_bytes
            )));
        }
        let message = MessageParser::new().parse(raw).ok_or_else(|| {
            MailError::invalid_request("inbound mail could not be parsed as RFC 5322")
        })?;

        let text_body = collect_body_text(
            message
                .text_body()
                .filter(|part| matches!(part.kind(), PartKind::Text)),
        );
        let html_body = collect_body_text(
            message
                .html_body()
                .filter(|part| matches!(part.kind(), PartKind::Html)),
        );

        let mut collector = AttachmentCollector::new(limits);
        for part in message.attachments() {
            collector.push(part)?;
        }
        for part in message.parts() {
            if matches!(part.kind(), PartKind::InlineBinary) && part.content_id().is_some() {
                collector.push(part)?;
            }
        }

        let date = message.date();
        Ok(Self {
            message_id: message.message_id().map(str::to_owned),
            subject: message.subject().map(str::to_owned),
            from: convert_addresses(message.from()),
            to: convert_addresses(message.to()),
            cc: convert_addresses(message.cc()),
            reply_to: convert_addresses(message.reply_to()),
            date_rfc3339: date.map(|dt| dt.to_rfc3339()),
            date_timestamp: date.map(|dt| dt.to_timestamp()),
            in_reply_to: convert_text_list(message.in_reply_to()),
            references: convert_text_list(message.references()),
            text_body,
            html_body,
            attachments: collector.attachments,
            inline_assets: collector.inline_assets,
            raw_size: raw.len(),
        })
    }
}

struct AttachmentCollector<'a> {
    limits: &'a InboundMailLimits,
    seen: HashSet<PartId>,
    total_count: usize,
    total_bytes: usize,
    attachments: Vec<InboundAttachment>,
    inline_assets: Vec<InboundInlineAsset>,
}

impl<'a> AttachmentCollector<'a> {
    fn new(limits: &'a InboundMailLimits) -> Self {
        Self {
            limits,
            seen: HashSet::new(),
            total_count: 0,
            total_bytes: 0,
            attachments: Vec::new(),
            inline_assets: Vec::new(),
        }
    }

    fn push(&mut self, part: MessagePart<'_>) -> Result<(), MailError> {
        if !self.seen.insert(part.id()) {
            return Ok(());
        }
        self.total_count = self.total_count.saturating_add(1);
        if self.total_count > self.limits.max_attachments {
            return Err(MailError::invalid_request(format!(
                "inbound mail attachment count exceeds max_attachments ({})",
                self.limits.max_attachments
            )));
        }
        let decoded = part.decoded();
        let next_total = self.total_bytes.saturating_add(decoded.len());
        if next_total > self.limits.max_attachment_bytes {
            return Err(MailError::invalid_request(format!(
                "inbound mail total attachment bytes exceed max_attachment_bytes ({} bytes)",
                self.limits.max_attachment_bytes
            )));
        }
        self.total_bytes = next_total;
        let content_type = format_content_type(&part);
        let filename = part.attachment_name().map(str::to_owned);
        let content_id = part.content_id().map(str::to_owned);
        let data = Bytes::copy_from_slice(decoded.as_ref());
        if part.is_inline() {
            if let Some(cid) = content_id {
                self.inline_assets.push(InboundInlineAsset {
                    content_id: cid,
                    filename,
                    content_type,
                    data,
                });
                return Ok(());
            }
        }
        self.attachments.push(InboundAttachment {
            filename,
            content_type,
            content_id,
            data,
        });
        Ok(())
    }
}

fn collect_body_text<'m>(parts: impl Iterator<Item = MessagePart<'m>>) -> Option<String> {
    let mut chunks = Vec::new();
    for part in parts {
        if let Some(text) = part.text() {
            if !text.is_empty() {
                chunks.push(text.into_owned());
            }
        }
    }
    if chunks.is_empty() {
        None
    } else {
        Some(chunks.join("\n"))
    }
}

fn format_content_type(part: &MessagePart<'_>) -> String {
    match part.content_type() {
        Some(ct) => match ct.subtype() {
            Some(sub) => format!("{}/{sub}", ct.ctype()),
            None => ct.ctype().to_owned(),
        },
        None => "application/octet-stream".to_owned(),
    }
}

fn convert_addresses(list: Option<AddressList<'_>>) -> Vec<MailAddress> {
    let Some(list) = list else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for mailbox in list.mailboxes() {
        let Some(addr) = mailbox.address() else {
            continue;
        };
        let parsed = match mailbox.name() {
            Some(name) if !name.trim().is_empty() => {
                MailAddress::named(name, addr).or_else(|_| MailAddress::new(addr))
            }
            _ => MailAddress::new(addr),
        };
        if let Ok(address) = parsed {
            out.push(address);
        }
    }
    out
}

fn convert_text_list(list: Option<TextList<'_>>) -> Vec<String> {
    list.map(|items| items.iter().map(str::to_owned).collect())
        .unwrap_or_default()
}
