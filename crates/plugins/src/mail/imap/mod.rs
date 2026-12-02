//! 异步 IMAP4rev1 邮件接收客户端：支持 IMAPS (993) 隐式 TLS 与 STARTTLS (143) 升级、
//! 密码 `LOGIN` 与 `AUTHENTICATE XOAUTH2`、增量 `UID` 同步与 `UIDVALIDITY` 变更检测、
//! `IDLE` 实时监听、单封体积防炸弹护栏、`ImapFake` 内存替身与 Prometheus 指标。

mod account;
mod client;
mod config;
mod error;
mod fake;
mod metrics;
mod plugin;
#[cfg(test)]
mod tests;
mod transport;
mod types;

pub use account::ImapAccountConfig;
pub use client::ImapClient;
pub use config::{
    ImapConfig, DEFAULT_IMAP_IDLE_TIMEOUT, DEFAULT_IMAP_MAX_FETCH_BATCH,
    MAX_IMAP_FETCH_BATCH_LIMIT, MAX_IMAP_MESSAGE_BYTES_LIMIT,
};
pub use fake::ImapFake;
pub use plugin::{AppCtxImap, ImapCapability, ImapPlugin};
pub use types::{
    is_uid_validity_changed, ImapFetchBatch, ImapFetchedMessage, ImapIdleCancel, ImapIdleEvent,
    ImapUidCursor, MailboxInfo, MailboxStatus,
};
