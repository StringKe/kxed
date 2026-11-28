//! 应用测试用的数据工具：[`Factory`] 造数据，[`TestDatabase`] 给 PostgreSQL、MySQL 与 TiDB 上的每个测试一个独立的库。
//! SQLite 不需要它：`sqlite::memory:` 下每个 `TestApp` 本来就是一个新库。

mod database;
mod factory;
#[cfg(all(
    test,
    feature = "seaorm-migration",
    any(feature = "seaorm-postgres", feature = "seaorm-mysql")
))]
mod tests;

pub use database::TestDatabase;
pub use factory::{factory, Factory, FactoryBuilder};
