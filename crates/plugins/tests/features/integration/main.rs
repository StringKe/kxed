//! `kxed-plugins::features` 的合同测试，全部经公开 API 在 SQLite 文件库上运行；`shared` 模块标为 ignored，指向隔离的 PostgreSQL、MySQL 或 TiDB 测试库运行同一条主线。

mod audit;
mod capacity;
mod capacity_processes;
mod commands;
mod config;
mod flags;
mod layer;
mod lifecycle;
mod processes;
mod shared;
mod support;
