pub use kxed_plugins::mail::{
    AppCtxMail, MailAccountConfig, MailAddress, MailAttachment, MailAttachmentData, MailAuth,
    MailAuthMechanism, MailCapability, MailConfig, MailError, MailFake, MailMessage, MailPlugin,
    MailReceipt, MailTlsMode, Mailer, RecordedAttachment, RecordedMail,
    DEFAULT_MAX_ATTACHMENT_BYTES, DEFAULT_MAX_RECIPIENTS, MAX_ATTACHMENT_BYTES_LIMIT,
    MAX_RECIPIENTS_LIMIT,
};

#[cfg(any(feature = "mail-imap", feature = "mail-pop3"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "mail-imap", feature = "mail-pop3"))))]
pub use kxed_plugins::mail::{
    inbound, tls, InboundAttachment, InboundInlineAsset, InboundMail, InboundMailLimits,
    DEFAULT_MAX_INBOUND_ATTACHMENTS, DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES,
    DEFAULT_MAX_INBOUND_MESSAGE_BYTES,
};

#[cfg(feature = "mail-imap")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail-imap")))]
pub use kxed_plugins::mail::imap;

#[cfg(feature = "mail-pop3")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail-pop3")))]
pub use kxed_plugins::mail::pop3;
