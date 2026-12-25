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

#[cfg(not(test))]
mod channel;
#[cfg(test)]
pub(crate) mod channel;
mod channels;
mod commands;
mod config;
#[cfg(any(feature = "notify-fcm", feature = "notify-webpush"))]
mod credentials;
mod ctx;
mod error;
mod events;
#[cfg(feature = "notify-fcm")]
mod fcm;
mod inbox;
mod notification;
mod plugin;
mod relay;
mod send;
mod send_many;
mod sms;
#[cfg(all(feature = "notify", feature = "mail"))]
mod smtp;
mod store;
#[cfg(feature = "notify-webpush")]
mod webpush;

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
pub use channel::{ChannelDelivery, ChannelOutcome, NotifyChannel};
pub use channels::Channels;
pub use config::{MAX_BATCH_SIZE, NotifyConfig};
pub use ctx::AppCtxNotify;
pub use error::NotifyError;
pub use events::{NotifyEvent, NotifyEventHook, NotifyEventOutcome, NotifyEventSink};
#[cfg(feature = "notify-fcm")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify-fcm")))]
pub use fcm::{
    DEFAULT_FCM_ENDPOINT_BASE, DEFAULT_FCM_TOKEN_URI, FcmChannel, FcmConfig, FcmCredentialFuture,
    FcmCredentialResolver, FcmError, FcmMessage, FcmTarget,
};
pub use inbox::{DatabaseNotification, Notifications};
pub use notification::{
    MAX_BODY_BYTES, MAX_NAME_BYTES, MAX_RECIPIENT_ID_BYTES, MAX_RECIPIENT_KIND_BYTES, Notification,
    Recipient,
};
pub use plugin::{NotifyCapability, NotifyPlugin};
pub use relay::{NotifyRelay, RelayReport};
pub use send::{Notify, Sent};
pub use send_many::NotifyMany;
pub use sms::{
    SmsAttemptTrace, SmsCapabilities, SmsChannel, SmsDeliveryReceipt, SmsDeliveryReport,
    SmsDeliveryStatus, SmsDispatchResult, SmsError, SmsMessage, SmsOutcome, SmsProvider,
    SmsReceipt, SmsReceiptResolver, SmsReportFuture, SmsReportOutcome, SmsRouter, SmsSendFuture,
};
#[cfg(all(feature = "notify", feature = "mail"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "notify", feature = "mail"))))]
pub use smtp::{SmtpChannel, SmtpChannelAttachment, SmtpChannelMessage};
pub use store::{
    ChannelStatus, DEAD_LETTER_TABLE, DeadLetter, DeadLetterReplay, MAX_COUNTED_PENDING_ROWS,
    MAX_PURGE_IDS, MAX_REPLAY_ROWS, NOTIFICATIONS_TABLE, NewNotification, NotifyStore,
    NotifyStoreBackend, NotifyStoreFuture, NotifyTables, OUTBOX_TABLE, OutboxDelivery,
    SqlNotifyStore,
};
#[cfg(feature = "notify-webpush")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify-webpush")))]
pub use webpush::{
    DECLARATIVE_WEBPUSH_CONTENT_TYPE, DECLARATIVE_WEBPUSH_VERSION, DEFAULT_VAPID_EXPIRATION,
    DEFAULT_WEBPUSH_CONTENT_TYPE, DEFAULT_WEBPUSH_TTL, DeclarativeWebPushNotification,
    MAX_VAPID_EXPIRATION, MAX_WEBPUSH_PAYLOAD_BYTES, WebPushChannel, WebPushConfig,
    WebPushCredentialFuture, WebPushCredentialResolver, WebPushError, WebPushMessage,
    WebPushNotification, WebPushNotificationAction, WebPushSubscription, WebPushUrgency,
    encrypt_web_push_payload, sign_vapid_jwt,
};

#[cfg(doctest)]
mod readme_examples {}
