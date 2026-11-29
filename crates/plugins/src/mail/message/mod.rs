mod encode;
mod mime;

pub(crate) use encode::PreparedMail;

use crate::mail::{
    MailAttachment, MailError, DEFAULT_MAX_ATTACHMENT_BYTES, DEFAULT_MAX_RECIPIENTS,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AddressInput {
    Raw(String),
    Named { name: String, address: String },
}

#[cfg(feature = "templates")]
#[derive(Clone, Debug)]
pub(crate) struct TemplateSpec {
    pub(crate) name: String,
    pub(crate) context: Result<serde_json::Value, String>,
}

/// 待发送邮件的声明式构建器；构造期可调用 [`Self::validate`] 预检，发送时强制执行地址格式、CRLF 注入、收件人数与附件体积校验。
#[derive(Clone, Debug, Default)]
pub struct MailMessage {
    pub(crate) from: Option<AddressInput>,
    pub(crate) to: Vec<AddressInput>,
    pub(crate) cc: Vec<AddressInput>,
    pub(crate) bcc: Vec<AddressInput>,
    pub(crate) reply_to: Option<AddressInput>,
    pub(crate) subject: String,
    pub(crate) text: Option<String>,
    pub(crate) html: Option<String>,
    #[cfg(feature = "templates")]
    pub(crate) html_template: Option<TemplateSpec>,
    pub(crate) attachments: Vec<MailAttachment>,
    pub(crate) message_id: Option<String>,
    pub(crate) headers: Vec<(String, String)>,
}

impl MailMessage {
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn from(mut self, address: impl Into<String>) -> Self {
        self.from = Some(AddressInput::Raw(address.into()));
        self
    }

    #[must_use]
    pub fn named_from(mut self, name: impl Into<String>, address: impl Into<String>) -> Self {
        self.from = Some(AddressInput::Named {
            name: name.into(),
            address: address.into(),
        });
        self
    }

    #[must_use]
    pub fn to(mut self, address: impl Into<String>) -> Self {
        self.to.push(AddressInput::Raw(address.into()));
        self
    }

    #[must_use]
    pub fn named_to(mut self, name: impl Into<String>, address: impl Into<String>) -> Self {
        self.to.push(AddressInput::Named {
            name: name.into(),
            address: address.into(),
        });
        self
    }

    #[must_use]
    pub fn extend_to<I, S>(mut self, addresses: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.to.extend(
            addresses
                .into_iter()
                .map(|item| AddressInput::Raw(item.into())),
        );
        self
    }

    #[must_use]
    pub fn cc(mut self, address: impl Into<String>) -> Self {
        self.cc.push(AddressInput::Raw(address.into()));
        self
    }

    #[must_use]
    pub fn named_cc(mut self, name: impl Into<String>, address: impl Into<String>) -> Self {
        self.cc.push(AddressInput::Named {
            name: name.into(),
            address: address.into(),
        });
        self
    }

    #[must_use]
    pub fn extend_cc<I, S>(mut self, addresses: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.cc.extend(
            addresses
                .into_iter()
                .map(|item| AddressInput::Raw(item.into())),
        );
        self
    }

    #[must_use]
    pub fn bcc(mut self, address: impl Into<String>) -> Self {
        self.bcc.push(AddressInput::Raw(address.into()));
        self
    }

    #[must_use]
    pub fn named_bcc(mut self, name: impl Into<String>, address: impl Into<String>) -> Self {
        self.bcc.push(AddressInput::Named {
            name: name.into(),
            address: address.into(),
        });
        self
    }

    #[must_use]
    pub fn extend_bcc<I, S>(mut self, addresses: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.bcc.extend(
            addresses
                .into_iter()
                .map(|item| AddressInput::Raw(item.into())),
        );
        self
    }

    #[must_use]
    pub fn reply_to(mut self, address: impl Into<String>) -> Self {
        self.reply_to = Some(AddressInput::Raw(address.into()));
        self
    }

    #[must_use]
    pub fn named_reply_to(mut self, name: impl Into<String>, address: impl Into<String>) -> Self {
        self.reply_to = Some(AddressInput::Named {
            name: name.into(),
            address: address.into(),
        });
        self
    }

    #[must_use]
    pub fn subject(mut self, subject: impl Into<String>) -> Self {
        self.subject = subject.into();
        self
    }

    #[must_use]
    pub fn text(mut self, body: impl Into<String>) -> Self {
        self.text = Some(body.into());
        self
    }

    #[must_use]
    pub fn html(mut self, body: impl Into<String>) -> Self {
        self.html = Some(body.into());
        self
    }

    /// 通过 `TemplatesPlugin` 在发送时渲染 HTML 模板作为 HTML 正文；可同时设置 `.text(...)` 提供纯文本回退。
    #[cfg(feature = "templates")]
    #[cfg_attr(docsrs, doc(cfg(feature = "templates")))]
    #[must_use]
    pub fn html_template<S: serde::Serialize>(
        mut self,
        name: impl Into<String>,
        context: S,
    ) -> Self {
        self.html_template = Some(TemplateSpec {
            name: name.into(),
            context: serde_json::to_value(context).map_err(|error| error.to_string()),
        });
        self
    }

    #[must_use]
    pub fn attachment(mut self, attachment: MailAttachment) -> Self {
        self.attachments.push(attachment);
        self
    }

    /// 显式指定 `Message-ID`（形如 `<id@example.com>`），用于在至少一次投递重发时供收件端幂等去重。
    #[must_use]
    pub fn message_id(mut self, id: impl Into<String>) -> Self {
        self.message_id = Some(id.into());
        self
    }

    /// 添加自定义扩展 Header（例如 `X-Correlation-Id`）；禁止覆写信封与 MIME 关键头及包含 CRLF。
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// 按默认上限（50 收件人、20 MiB 内存附件）执行构造期校验；发件人未填时需在 `mail.from_address` 配置默认值。
    pub fn validate(&self) -> Result<(), MailError> {
        self.validate_limits(DEFAULT_MAX_RECIPIENTS, DEFAULT_MAX_ATTACHMENT_BYTES)
    }

    /// 按指定上限执行构造期静态校验（邮箱格式、CRLF 注入、收件人总数、主题、正文与内存附件体积）。
    pub fn validate_limits(
        &self,
        max_recipients: usize,
        max_attachment_bytes: usize,
    ) -> Result<(), MailError> {
        encode::validate_message(self, max_recipients, max_attachment_bytes)
    }
}
