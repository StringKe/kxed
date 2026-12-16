//! TiDB / MySQL SQL 过滤全量对拍测试。
//! 连接本机 TiDB/MySQL 自动建临时库并在结束时无条件清理，可通过 `KXED_TEST_TIDB_URL` 覆盖。

mod dataset;
mod parity;
mod policy_suite;
mod reject;
mod store_admin;
mod support;
