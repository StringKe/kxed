#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub use kxed_plugins::notify::HttpChannel;
#[cfg(feature = "notify-webpush")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify-webpush")))]
pub use kxed_plugins::notify::{
    encrypt_web_push_payload, sign_vapid_jwt, DeclarativeWebPushNotification, WebPushChannel,
    WebPushConfig, WebPushCredentialFuture, WebPushCredentialResolver, WebPushError,
    WebPushMessage, WebPushNotification, WebPushNotificationAction, WebPushSubscription,
    WebPushUrgency, DECLARATIVE_WEBPUSH_CONTENT_TYPE, DECLARATIVE_WEBPUSH_VERSION,
    DEFAULT_VAPID_EXPIRATION, DEFAULT_WEBPUSH_CONTENT_TYPE, DEFAULT_WEBPUSH_TTL,
    MAX_VAPID_EXPIRATION, MAX_WEBPUSH_PAYLOAD_BYTES,
};
pub use kxed_plugins::notify::{
    AppCtxNotify, ChannelDelivery, ChannelOutcome, ChannelStatus, Channels, DatabaseNotification,
    DeadLetter, DeadLetterReplay, NewNotification, Notification, Notifications, Notify,
    NotifyCapability, NotifyChannel, NotifyConfig, NotifyError, NotifyMany, NotifyPlugin,
    NotifyRelay, NotifyStore, NotifyStoreBackend, NotifyStoreFuture, NotifyTables, OutboxDelivery,
    Recipient, RelayReport, Sent, SmsAttemptTrace, SmsCapabilities, SmsChannel, SmsDeliveryReceipt,
    SmsDeliveryReport, SmsDeliveryStatus, SmsDispatchResult, SmsError, SmsMessage, SmsOutcome,
    SmsProvider, SmsReceipt, SmsReceiptResolver, SmsReportFuture, SmsReportOutcome, SmsRouter,
    SmsSendFuture, SqlNotifyStore, DEAD_LETTER_TABLE, MAX_BATCH_SIZE, MAX_BODY_BYTES,
    MAX_COUNTED_PENDING_ROWS, MAX_NAME_BYTES, MAX_PURGE_IDS, MAX_RECIPIENT_ID_BYTES,
    MAX_RECIPIENT_KIND_BYTES, MAX_REPLAY_ROWS, NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
#[cfg(feature = "notify-fcm")]
#[cfg_attr(docsrs, doc(cfg(feature = "notify-fcm")))]
pub use kxed_plugins::notify::{
    FcmChannel, FcmConfig, FcmCredentialFuture, FcmCredentialResolver, FcmError, FcmMessage,
    FcmTarget, DEFAULT_FCM_ENDPOINT_BASE, DEFAULT_FCM_TOKEN_URI,
};
#[cfg(feature = "mail")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail")))]
pub use kxed_plugins::notify::{SmtpChannel, SmtpChannelAttachment, SmtpChannelMessage};
