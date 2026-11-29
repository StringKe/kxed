mod payload;

pub use payload::{SmtpChannelAttachment, SmtpChannelMessage};

use crate::mail::{AppCtxMail, MailAddress, MailCapability, MailError, MailMessage};
use crate::notify::{ChannelDelivery, NotifyChannel};
use kxed_core::plugin::PluginDeclaration;
use kxed_core::AppCtx;
use serde_json::Value;

const DEFAULT_MESSAGE_ID_DOMAIN: &str = "kxed.local";

/// 通过 `MailPlugin` 投递 Outbox 邮件的内置通知通道；支持对象存储附件引用与稳定 `Message-ID` 幂等去重。
/// 临时错误（4xx/超时/连接故障/存储抖动）按 `CallFailure` 自动退避重试，永久拒绝（5xx/格式错误/对象不存在）直接移入死信队列。
#[derive(Clone, Debug, Default)]
pub struct SmtpChannel {
    from: Option<String>,
    message_id_domain: Option<String>,
}

impl SmtpChannel {
    pub fn new() -> Self {
        Self::default()
    }

    /// 指定本通道缺省发件人（支持 `user@example.com` 或 `Name <user@example.com>`）；Outbox 正文未提供 `from` 时生效。
    #[must_use]
    pub fn with_from(mut self, address: impl Into<String>) -> Self {
        self.from = Some(address.into());
        self
    }

    /// 指定自动生成的幂等 `Message-ID`（`<notify-{outbox_id}@{domain}>`）所用域名。
    #[must_use]
    pub fn with_message_id_domain(mut self, domain: impl Into<String>) -> Self {
        self.message_id_domain = Some(domain.into());
        self
    }

    fn resolve_message_id(&self, payload: &SmtpChannelMessage, outbox_id: u64) -> String {
        if let Some(id) = payload.explicit_message_id() {
            return id.to_owned();
        }
        let domain = self
            .message_id_domain
            .as_deref()
            .filter(|value| !value.trim().is_empty())
            .map(str::to_owned)
            .or_else(|| {
                payload
                    .explicit_from()
                    .or(self.from.as_deref())
                    .and_then(|raw| MailAddress::parse(raw).ok())
                    .and_then(|parsed| parsed.domain().map(str::to_owned))
            })
            .unwrap_or_else(|| DEFAULT_MESSAGE_ID_DOMAIN.to_owned());
        format!("<notify-{outbox_id}@{domain}>")
    }

    fn build_mail_message(
        &self,
        payload: SmtpChannelMessage,
        outbox_id: u64,
    ) -> Result<MailMessage, MailError> {
        let message_id = self.resolve_message_id(&payload, outbox_id);
        let parts = payload.into_parts();
        let mut message = MailMessage::new()
            .subject(parts.subject)
            .extend_to(parts.to)
            .extend_cc(parts.cc)
            .extend_bcc(parts.bcc)
            .message_id(message_id);
        if let Some(address) = parts.from.or_else(|| self.from.clone()) {
            message = message.from(address);
        }
        if let Some(reply_to) = parts.reply_to {
            message = message.reply_to(reply_to);
        }
        if let Some(text) = parts.text {
            message = message.text(text);
        }
        if let Some(html) = parts.html {
            message = message.html(html);
        } else if let Some(template) = parts.template {
            message = apply_template(message, template, parts.template_context)?;
        }
        for (name, value) in parts.headers {
            message = message.header(name, value);
        }
        for attachment in parts.attachments {
            message = message.attachment(attachment.into_mail_attachment()?);
        }
        Ok(message)
    }
}

impl NotifyChannel for SmtpChannel {
    type Error = MailError;

    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require_capability::<MailCapability>();
    }

    async fn deliver(&self, ctx: &AppCtx, delivery: &ChannelDelivery) -> Result<(), MailError> {
        let payload: SmtpChannelMessage =
            serde_json::from_value(delivery.body.clone()).map_err(|error| {
                MailError::InvalidRequest {
                    reason: format!("invalid smtp channel payload: {error}"),
                }
            })?;
        let mailer = ctx.mailer().map_err(|_| MailError::InvalidRequest {
            reason: "MailPlugin is not registered".to_owned(),
        })?;
        let message = self.build_mail_message(payload, delivery.outbox_id)?;
        mailer.send(message).await.map(|_| ())
    }
}

#[cfg(feature = "templates")]
fn apply_template(
    message: MailMessage,
    template: String,
    context: Option<Value>,
) -> Result<MailMessage, MailError> {
    let context = context.unwrap_or_else(|| Value::Object(serde_json::Map::new()));
    Ok(message.html_template(template, context))
}

#[cfg(not(feature = "templates"))]
fn apply_template(
    _message: MailMessage,
    _template: String,
    _context: Option<Value>,
) -> Result<MailMessage, MailError> {
    Err(MailError::TemplateFailed {
        reason: "templates feature is required to render smtp channel templates".to_owned(),
    })
}
