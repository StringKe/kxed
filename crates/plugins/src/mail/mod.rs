//! 为 kxed 提供通用 SMTP 邮件发送能力：`mail.*` 配置连接池、TLS 模式、超时与收件人/附件上限；
//! 失败按 `CallFailure` 精确区分 4xx/网络超时（可重试）与 5xx/参数校验（不可重试），内置 `MailFake` 替身供测试零网络验证。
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

mod address;
mod attachment;
mod config;
mod ctx;
mod error;
mod fake;
mod mailer;
mod message;
mod metrics;
mod plugin;

pub use address::MailAddress;
pub use attachment::{MailAttachment, MailAttachmentData};
pub use config::{
    MailConfig, MailTlsMode, DEFAULT_MAX_ATTACHMENT_BYTES, DEFAULT_MAX_RECIPIENTS,
    MAX_ATTACHMENT_BYTES_LIMIT, MAX_RECIPIENTS_LIMIT,
};
pub use ctx::AppCtxMail;
pub use error::MailError;
pub use fake::{MailFake, RecordedAttachment, RecordedMail};
pub use mailer::{MailReceipt, Mailer};
pub use message::MailMessage;
pub use plugin::{MailCapability, MailPlugin};
