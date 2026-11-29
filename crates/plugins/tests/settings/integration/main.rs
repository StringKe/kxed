//! `kxed-plugins::settings` 的合同测试，全部经公开 API 在 SQLite 文件库上运行；`shared` 模块标为 ignored，指向隔离的 PostgreSQL、MySQL 或 TiDB 测试库运行同一条主线。

mod audit;
mod config;
mod lifecycle;
#[cfg(feature = "settings-fly")]
mod locale;
#[cfg(feature = "settings-fly")]
mod navigation;
#[cfg(feature = "settings-fly")]
mod page;
mod shared;
mod support;
mod values;
