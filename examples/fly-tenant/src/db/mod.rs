//! 账户、成员资格、session、审计记录与订单共用一个 SQLite 文件，多个进程打开同一路径即共享全部状态。
//! 账户表与订单表由本模块的 `Migrator` 建出，认证记录与 session 表由 `FlyAccountPlugin::seaorm` 在 start 时建出。

pub mod accounts;
mod migration;

pub use migration::{Migrator, account_tables, lock};

use kxed::plugins::seaorm::sea_orm::DatabaseConnection;

pub type Db = DatabaseConnection;
