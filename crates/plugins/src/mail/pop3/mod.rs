//! 为 kxed 提供异步 POP3 邮件接收能力（POP3S 995 隐式 TLS / STLS 110 升级、`USER/PASS` 与 `AUTH XOAUTH2`）；
//! 支持 `mail_pop3.*` 单账号配置、动态多账号 `Pop3Client::connect(&account)`、`UIDL` 增量拉取、`LIST` 体积预检、
//! `CallFailure` 错误分级、`kxed_mail_pop3_*` 指标以及零网络内存替身 `Pop3Fake`。

mod client;
mod codec;
mod config;
mod fake;
mod metrics;
mod ops;
mod plugin;
#[cfg(test)]
mod tests;
mod transport;
mod types;

pub use client::Pop3Client;
pub use config::{
    Pop3AccountConfig, Pop3Config, DEFAULT_MAX_POP3_FETCH_BATCH, DEFAULT_MAX_POP3_MESSAGE_BYTES,
    MAX_POP3_FETCH_BATCH_LIMIT, MAX_POP3_MESSAGE_BYTES_LIMIT,
};
pub use fake::Pop3Fake;
pub use plugin::{AppCtxPop3, Pop3Capability, Pop3Plugin};
pub use types::{Pop3FetchedMail, Pop3MessageInfo, Pop3Stat, Pop3UidlEntry};
