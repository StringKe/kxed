use super::{AddressInput, MailMessage};
use crate::mail::address::{
    validate_custom_header_name, validate_header_text, validate_message_id,
};
use crate::mail::attachment::{resolve_attachments, ResolvedAttachment};
use crate::mail::{MailAddress, MailError};

#[cfg(feature = "templates")]
use super::TemplateSpec;

const MAX_SUBJECT_BYTES: usize = 998;
const MAX_CUSTOM_HEADERS: usize = 32;

impl AddressInput {
    pub(super) fn resolve(&self) -> Result<MailAddress, MailError> {
        match self {
            Self::Raw(raw) => MailAddress::parse(raw),
            Self::Named { name, address } => MailAddress::named(name, address),
        }
    }
}

pub(crate) struct PreparedMail {
    pub(crate) from: MailAddress,
    pub(crate) to: Vec<MailAddress>,
    pub(crate) cc: Vec<MailAddress>,
    pub(crate) bcc: Vec<MailAddress>,
    pub(crate) reply_to: Option<MailAddress>,
    pub(crate) subject: String,
    pub(crate) text: Option<String>,
    pub(crate) html: Option<String>,
    pub(crate) attachments: Vec<ResolvedAttachment>,
    pub(crate) message_id: Option<String>,
    pub(crate) headers: Vec<(String, String)>,
}

impl MailMessage {
    pub(crate) async fn prepare(
        self,
        default_from: Option<&MailAddress>,
        max_recipients: usize,
        max_attachment_bytes: usize,
        #[cfg(any(feature = "object-store", feature = "templates"))] state: Option<
            &kxed_core::plugin::AppState,
        >,
    ) -> Result<(PreparedMail, usize), MailError> {
        let from = match self.from {
            Some(input) => input.resolve()?,
            None => default_from.cloned().ok_or_else(|| {
                MailError::invalid_request(
                    "missing sender address: set MailMessage::from or configure mail.from_address",
                )
            })?,
        };
        let recipients = validate_recipients(&self.to, &self.cc, &self.bcc, max_recipients)?;
        let reply_to = self
            .reply_to
            .as_ref()
            .map(AddressInput::resolve)
            .transpose()?;
        validate_subject(&self.subject)?;
        let html = resolve_html_body(
            self.html,
            #[cfg(feature = "templates")]
            self.html_template,
            #[cfg(feature = "templates")]
            state,
        )?;
        if self.text.is_none() && html.is_none() {
            return Err(MailError::invalid_request(
                "mail message must provide text body, html body, or html template",
            ));
        }
        let message_id = self
            .message_id
            .as_deref()
            .map(validate_message_id)
            .transpose()?;
        validate_custom_headers(&self.headers)?;
        let (attachments, attachment_bytes) = resolve_attachments(
            &self.attachments,
            max_attachment_bytes,
            #[cfg(feature = "object-store")]
            state,
        )
        .await?;
        let prepared = PreparedMail {
            from,
            to: recipients.to,
            cc: recipients.cc,
            bcc: recipients.bcc,
            reply_to,
            subject: self.subject,
            text: self.text,
            html,
            attachments,
            message_id,
            headers: self.headers,
        };
        Ok((prepared, attachment_bytes))
    }
}

pub(super) fn validate_message(
    message: &MailMessage,
    max_recipients: usize,
    max_attachment_bytes: usize,
) -> Result<(), MailError> {
    if let Some(from) = &message.from {
        from.resolve()?;
    }
    validate_recipients(&message.to, &message.cc, &message.bcc, max_recipients)?;
    if let Some(reply_to) = &message.reply_to {
        reply_to.resolve()?;
    }
    validate_subject(&message.subject)?;
    validate_body_present(message)?;
    if let Some(id) = &message.message_id {
        validate_message_id(id)?;
    }
    validate_custom_headers(&message.headers)?;
    let mut memory_bytes = 0usize;
    for item in &message.attachments {
        item.validate()?;
        memory_bytes = memory_bytes.saturating_add(item.memory_len());
        if memory_bytes > max_attachment_bytes {
            return Err(MailError::invalid_request(format!(
                "total attachment size exceeds mail.max_attachment_bytes ({max_attachment_bytes} bytes)"
            )));
        }
    }
    Ok(())
}

struct ValidatedRecipients {
    to: Vec<MailAddress>,
    cc: Vec<MailAddress>,
    bcc: Vec<MailAddress>,
}

fn validate_recipients(
    to: &[AddressInput],
    cc: &[AddressInput],
    bcc: &[AddressInput],
    max_recipients: usize,
) -> Result<ValidatedRecipients, MailError> {
    let total = to.len().saturating_add(cc.len()).saturating_add(bcc.len());
    if total == 0 {
        return Err(MailError::invalid_request(
            "mail message must have at least one recipient",
        ));
    }
    if total > max_recipients {
        return Err(MailError::invalid_request(format!(
            "recipient count {total} exceeds mail.max_recipients ({max_recipients})"
        )));
    }
    let to = to
        .iter()
        .map(AddressInput::resolve)
        .collect::<Result<Vec<_>, _>>()?;
    let cc = cc
        .iter()
        .map(AddressInput::resolve)
        .collect::<Result<Vec<_>, _>>()?;
    let bcc = bcc
        .iter()
        .map(AddressInput::resolve)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ValidatedRecipients { to, cc, bcc })
}

fn validate_subject(subject: &str) -> Result<(), MailError> {
    validate_header_text("subject", subject)?;
    if subject.trim().is_empty() || subject.len() > MAX_SUBJECT_BYTES {
        return Err(MailError::invalid_request(
            "subject must be 1..=998 bytes without control characters",
        ));
    }
    Ok(())
}

fn validate_body_present(message: &MailMessage) -> Result<(), MailError> {
    #[cfg(feature = "templates")]
    let has_template = message.html_template.is_some();
    #[cfg(not(feature = "templates"))]
    let has_template = false;
    if message.text.is_none() && message.html.is_none() && !has_template {
        return Err(MailError::invalid_request(
            "mail message must provide text body, html body, or html template",
        ));
    }
    Ok(())
}

fn validate_custom_headers(headers: &[(String, String)]) -> Result<(), MailError> {
    if headers.len() > MAX_CUSTOM_HEADERS {
        return Err(MailError::invalid_request(format!(
            "custom header count exceeds limit ({MAX_CUSTOM_HEADERS})"
        )));
    }
    for (name, value) in headers {
        validate_custom_header_name(name)?;
        validate_header_text(name, value)?;
    }
    Ok(())
}

fn resolve_html_body(
    html: Option<String>,
    #[cfg(feature = "templates")] template: Option<TemplateSpec>,
    #[cfg(feature = "templates")] state: Option<&kxed_core::plugin::AppState>,
) -> Result<Option<String>, MailError> {
    if html.is_some() {
        return Ok(html);
    }
    #[cfg(feature = "templates")]
    if let Some(spec) = template {
        let context = spec.context.map_err(|reason| MailError::TemplateFailed {
            reason: format!("failed to serialize template context: {reason}"),
        })?;
        let templates = state
            .and_then(|state| state.get::<crate::templates::Templates>())
            .ok_or_else(|| MailError::TemplateFailed {
                reason: "TemplatesPlugin is not registered".to_owned(),
            })?;
        let rendered =
            templates
                .render(&spec.name, context)
                .map_err(|error| MailError::TemplateFailed {
                    reason: error.to_string(),
                })?;
        return Ok(Some(rendered.into_body()));
    }
    Ok(None)
}
