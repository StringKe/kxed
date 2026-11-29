#[cfg(feature = "http-client")]
#[cfg_attr(docsrs, doc(cfg(feature = "http-client")))]
pub use kxed_plugins::notify::HttpChannel;
pub use kxed_plugins::notify::{
    AppCtxNotify, ChannelDelivery, ChannelStatus, Channels, DatabaseNotification, DeadLetter,
    DeadLetterReplay, Notification, Notifications, Notify, NotifyCapability, NotifyChannel,
    NotifyConfig, NotifyError, NotifyPlugin, NotifyRelay, NotifyStore, Recipient, RecipientUpdate,
    RelayReport, Sent, DEAD_LETTER_TABLE, MAX_BATCH_SIZE, MAX_BODY_BYTES, MAX_COUNTED_PENDING_ROWS,
    MAX_NAME_BYTES, MAX_PURGE_IDS, MAX_RECIPIENT_ID_BYTES, MAX_RECIPIENT_KIND_BYTES,
    MAX_REPLAY_ROWS, NOTIFICATIONS_TABLE, OUTBOX_TABLE,
};
#[cfg(feature = "mail")]
#[cfg_attr(docsrs, doc(cfg(feature = "mail")))]
pub use kxed_plugins::notify::{SmtpChannel, SmtpChannelAttachment, SmtpChannelMessage};
