pub use kxed_plugins::mail::{
    AppCtxMail, DEFAULT_EVENT_CHANNEL_CAPACITY, DEFAULT_MAX_ATTACHMENT_BYTES,
    DEFAULT_MAX_RECIPIENTS, MAX_ATTACHMENT_BYTES_LIMIT, MAX_RECIPIENTS_LIMIT, MailAccountConfig,
    MailAddress, MailAttachment, MailAttachmentData, MailAuth, MailAuthMechanism, MailCapability,
    MailConfig, MailError, MailEvent, MailEventBus, MailFake, MailMessage, MailPlugin, MailReceipt,
    MailSendFailedEvent, MailSentEvent, MailTlsMode, Mailer, RecordedAttachment, RecordedMail,
};

#[cfg(any(feature = "mail-imap", feature = "mail-pop3"))]
pub use kxed_plugins::mail::{
    DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES, DEFAULT_MAX_INBOUND_ATTACHMENTS,
    DEFAULT_MAX_INBOUND_MESSAGE_BYTES, InboundAttachment, InboundInlineAsset, InboundMail,
    InboundMailLimits, inbound, tls,
};

#[cfg(feature = "mail-imap")]
pub use kxed_plugins::mail::imap;

#[cfg(feature = "mail-pop3")]
pub use kxed_plugins::mail::pop3;
