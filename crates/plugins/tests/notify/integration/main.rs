//! `kxed-plugins::notify` 的合同测试，全部经公开 API 在 SQLite 文件库上运行；`shared` 模块标为 ignored，指向隔离的 PostgreSQL、MySQL 或 TiDB 测试库运行同一条主线。

mod channel;
mod column_width;
mod commands;
mod config;
#[cfg(feature = "notify-http")]
mod http_channel;
mod inbox;
mod lifecycle;
mod processes;
mod recipient_processes;
mod recipients;
mod relay;
mod send;
mod shared;
mod support;
