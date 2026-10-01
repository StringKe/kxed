use super::SeaOrmStore;
use sea_orm::{
    sea_query::LockType, ConnectionTrait, DatabaseConnection, DbBackend, DbErr, EntityTrait,
    Statement,
};

/// 与 `kxed_core::audit::MYSQL_VERSION_QUERY` 相同。Fly 不依赖 kxed-core，
/// 而 SeaORM 把 TiDB 报告为 `DbBackend::MySql`，只能查询版本串区分。
const VERSION_QUERY: &str = "SELECT CAST(VERSION() AS CHAR) AS version";

impl<E: EntityTrait> SeaOrmStore<E> {
    /// TiDB 默认拒绝 `LOCK IN SHARE MODE`，共享锁在 TiDB 上改取排他锁。
    /// 任何锁类型都先完成后端判定：事务开启后再从池里取连接查 VERSION()，池满时会自锁。
    pub(super) async fn row_lock(&self, lock: LockType) -> Result<LockType, DbErr> {
        let tidb = self.tidb.get_or_try_init(|| is_tidb(&self.db)).await?;
        if !matches!(lock, LockType::Share) {
            return Ok(lock);
        }
        Ok(if *tidb {
            LockType::Update
        } else {
            LockType::Share
        })
    }
}

async fn is_tidb(db: &DatabaseConnection) -> Result<bool, DbErr> {
    if db.get_database_backend() != DbBackend::MySql {
        return Ok(false);
    }
    let statement = Statement::from_string(DbBackend::MySql, VERSION_QUERY);
    let row = db
        .query_one_raw(statement)
        .await?
        .ok_or_else(|| DbErr::RecordNotFound("VERSION() returned no row".to_owned()))?;
    let version: String = row.try_get("", "version")?;
    Ok(version.contains("-TiDB-"))
}
