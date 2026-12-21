//! 为 kxed 提供统一邮件收发能力：`mail.smtp.*`（SMTP 发信）、`mail.imap.*`（IMAP4rev1 收信，`mail-imap`）与 `mail.pop3.*`（POP3 收信，`mail-pop3`）统一由 [`MailPlugin`] 管理；
//! 失败按 `CallFailure` 精确区分 4xx/网络超时（可重试）与 5xx/参数校验（不可重试），内置 `MailFake` / `ImapFake` / `Pop3Fake` 替身供测试零网络验证。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::mail::{AppCtxMail, MailMessage};
//!
//! async fn send_invoice(ctx: AppCtx) -> Result<(), AppErr> {
//!     let message = MailMessage::new()
//!         .to("ada@example.com")
//!         .subject("月度账单")
//!         .text("账单已生成，请查收。");
//!     ctx.mailer()?.send(message).await?;
//!     Ok(())
//! }
//! ```

mod account;
mod address;
mod attachment;
mod auth;
mod config;
mod ctx;
mod error;
mod events;
mod fake;
#[cfg(feature = "mail-imap")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail-imap")))]
pub mod imap;
#[cfg(any(feature = "mail-imap", feature = "mail-pop3"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "mail-imap", feature = "mail-pop3"))))]
pub mod inbound;
mod mailer;
mod message;
mod metrics;
mod plugin;
#[cfg(feature = "mail-pop3")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail-pop3")))]
pub mod pop3;
mod smtp;
#[cfg(any(feature = "mail-imap", feature = "mail-pop3"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "mail-imap", feature = "mail-pop3"))))]
pub mod tls;
mod trace;

pub use account::MailAccountConfig;
pub use address::MailAddress;
pub use attachment::{MailAttachment, MailAttachmentData};
pub use auth::{MailAuth, MailAuthMechanism};
pub use config::{
    MailConfig, MailTlsMode, DEFAULT_MAX_ATTACHMENT_BYTES, DEFAULT_MAX_RECIPIENTS,
    MAX_ATTACHMENT_BYTES_LIMIT, MAX_RECIPIENTS_LIMIT,
};
pub use ctx::AppCtxMail;
pub use error::MailError;
pub use events::{
    MailEvent, MailEventBus, MailSendFailedEvent, MailSentEvent, DEFAULT_EVENT_CHANNEL_CAPACITY,
};
pub use fake::{MailFake, RecordedAttachment, RecordedMail};
#[cfg(any(feature = "mail-imap", feature = "mail-pop3"))]
#[cfg_attr(docsrs, doc(cfg(any(feature = "mail-imap", feature = "mail-pop3"))))]
pub use inbound::{
    InboundAttachment, InboundInlineAsset, InboundMail, InboundMailLimits,
    DEFAULT_MAX_INBOUND_ATTACHMENTS, DEFAULT_MAX_INBOUND_ATTACHMENT_BYTES,
    DEFAULT_MAX_INBOUND_MESSAGE_BYTES,
};
pub use mailer::{MailReceipt, Mailer};
pub use message::MailMessage;
pub use plugin::{MailCapability, MailPlugin};
