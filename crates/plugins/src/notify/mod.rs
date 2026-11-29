//! 为 kxed 提供通知：一种通知声明自己走哪些通道，站内信与业务写入同一事务落库，在线推送与应用登记的通道经 outbox 由后台 relay 按租约投递，失败有退避、死信与运维命令。合同见 README。
//!
//! ```
//! use kxed_core::{AppCtx, AppCtxAccess, AppErr};
//! use kxed_plugins::notify::{AppCtxNotify, Channels, Notification, Recipient};
//! use serde_json::{json, Value};
//!
//! struct InvoicePaid {
//!     invoice: u64,
//! }
//!
//! impl Notification for InvoicePaid {
//!     const NAME: &'static str = "invoice_paid";
//!
//!     fn via(&self, _to: &Recipient) -> Channels {
//!         Channels::new().database().push()
//!     }
//!
//!     fn to_database(&self) -> Value {
//!         json!({ "invoice": self.invoice })
//!     }
//! }
//!
//! async fn paid(ctx: AppCtx) -> Result<(), AppErr> {
//!     let me = ctx.require_identity().await?;
//!     ctx.notify(me.uid(), InvoicePaid { invoice: 7 }).await?;
//!     Ok(())
//! }
//! ```

mod channel;
mod channels;
mod commands;
mod config;
mod ctx;
mod error;
mod inbox;
mod log_gate;
mod notification;
mod plugin;
mod relay;
mod send;
#[cfg(all(feature = "notify", feature = "mail"))]
mod smtp;
mod store;

#[cfg(any(
    feature = "notify-http",
    all(feature = "notify", feature = "http-client")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "notify-http",
        all(feature = "notify", feature = "http-client")
    )))
)]
pub use channel::HttpChannel;
pub use channel::{ChannelDelivery, NotifyChannel};
pub use channels::Channels;
pub use config::{NotifyConfig, MAX_BATCH_SIZE};
pub use ctx::AppCtxNotify;
pub use error::NotifyError;
pub use inbox::{DatabaseNotification, Notifications};
pub use notification::{
    Notification, Recipient, MAX_BODY_BYTES, MAX_NAME_BYTES, MAX_RECIPIENT_ID_BYTES,
    MAX_RECIPIENT_KIND_BYTES,
};
pub use plugin::{NotifyCapability, NotifyPlugin};
pub use relay::{NotifyRelay, RelayReport};
pub use send::{Notify, Sent};
#[cfg(all(feature = "notify", feature = "mail"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "notify", feature = "mail"))))]
pub use smtp::{SmtpChannel, SmtpChannelAttachment, SmtpChannelMessage};
pub use store::{
    ChannelStatus, DeadLetter, DeadLetterReplay, NotifyStore, RecipientUpdate, DEAD_LETTER_TABLE,
    MAX_COUNTED_PENDING_ROWS, MAX_PURGE_IDS, MAX_REPLAY_ROWS, NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};

#[cfg(doctest)]
mod readme_examples {}
