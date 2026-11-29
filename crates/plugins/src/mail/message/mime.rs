use super::PreparedMail;
use crate::mail::MailError;
use lettre::message::header::{ContentType, HeaderName, HeaderValue};
use lettre::message::{MessageBuilder, MultiPart, SinglePart};
use lettre::Message;

impl PreparedMail {
    pub(crate) fn to_lettre_message(&self) -> Result<Message, MailError> {
        let mut builder = Message::builder()
            .from(self.from.to_mailbox()?)
            .subject(&self.subject);
        for recipient in &self.to {
            builder = builder.to(recipient.to_mailbox()?);
        }
        for recipient in &self.cc {
            builder = builder.cc(recipient.to_mailbox()?);
        }
        for recipient in &self.bcc {
            builder = builder.bcc(recipient.to_mailbox()?);
        }
        if let Some(reply_to) = &self.reply_to {
            builder = builder.reply_to(reply_to.to_mailbox()?);
        }
        if let Some(message_id) = &self.message_id {
            builder = builder.message_id(Some(message_id.clone()));
        }
        for (name, value) in &self.headers {
            let header_name = HeaderName::new_from_ascii(name.clone()).map_err(|_| {
                MailError::invalid_request(format!("invalid custom header name {name:?}"))
            })?;
            builder = builder.raw_header(HeaderValue::new(header_name, value.clone()));
        }
        attach_mime_body(builder, self)
    }
}

fn attach_mime_body(builder: MessageBuilder, mail: &PreparedMail) -> Result<Message, MailError> {
    let mut inline_parts = Vec::new();
    let mut file_parts = Vec::new();
    for item in &mail.attachments {
        let part = item.to_single_part()?;
        if item.inline_content_id.is_some() {
            inline_parts.push(part);
        } else {
            file_parts.push(part);
        }
    }
    let built = match (
        &mail.text,
        &mail.html,
        inline_parts.is_empty(),
        file_parts.is_empty(),
    ) {
        (Some(text), None, true, true) => {
            builder.header(ContentType::TEXT_PLAIN).body(text.clone())
        }
        (None, Some(html), true, true) => builder.header(ContentType::TEXT_HTML).body(html.clone()),
        _ => {
            let content =
                build_content_part(mail.text.as_deref(), mail.html.as_deref(), inline_parts);
            let multipart = if file_parts.is_empty() {
                match content {
                    ContentPart::Multi(part) => part,
                    ContentPart::Single(part) => MultiPart::mixed().singlepart(part),
                }
            } else {
                let mut mixed = match content {
                    ContentPart::Multi(part) => MultiPart::mixed().multipart(part),
                    ContentPart::Single(part) => MultiPart::mixed().singlepart(part),
                };
                for part in file_parts {
                    mixed = mixed.singlepart(part);
                }
                mixed
            };
            builder.multipart(multipart)
        }
    };
    built.map_err(|error| {
        MailError::invalid_request(format!("failed to encode MIME message: {error}"))
    })
}

enum ContentPart {
    Single(SinglePart),
    Multi(MultiPart),
}

fn build_content_part(
    text: Option<&str>,
    html: Option<&str>,
    inline_parts: Vec<SinglePart>,
) -> ContentPart {
    let base = match (text, html) {
        (Some(text), Some(html)) => ContentPart::Multi(MultiPart::alternative_plain_html(
            text.to_owned(),
            html.to_owned(),
        )),
        (Some(text), None) => ContentPart::Single(SinglePart::plain(text.to_owned())),
        (None, Some(html)) => ContentPart::Single(SinglePart::html(html.to_owned())),
        (None, None) => ContentPart::Single(SinglePart::plain(String::new())),
    };
    if inline_parts.is_empty() {
        return base;
    }
    let mut related = match base {
        ContentPart::Multi(part) => MultiPart::related().multipart(part),
        ContentPart::Single(part) => MultiPart::related().singlepart(part),
    };
    for part in inline_parts {
        related = related.singlepart(part);
    }
    ContentPart::Multi(related)
}
