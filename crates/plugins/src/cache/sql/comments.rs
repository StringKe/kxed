//! SQL 缓存表在 MySQL / TiDB 上的中文表、列与索引注释。

use super::schema::specs;
use crate::cache::CacheTables;
use crate::seaorm::SqlDialect;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};

pub(super) const ENTRIES_TABLE_COMMENT: &str = "SQL 缓存条目：普通值、计数器与过期时间";
pub(super) const LOCKS_TABLE_COMMENT: &str = "SQL 缓存分布式锁：带持有者与过期时间的互斥锁";
pub(super) const META_TABLE_COMMENT: &str = "SQL 缓存命名空间元数据：记录当前代数用于整体失效";
pub(super) const SORTED_SETS_TABLE_COMMENT: &str = "SQL 缓存有序集合：按集合与分值存放成员";

pub(super) const ENTRIES_EXPIRY_INDEX_COMMENT: &str = "按过期时刻清理缓存条目";
pub(super) const LOCKS_EXPIRY_INDEX_COMMENT: &str = "按过期时刻清理缓存锁";
pub(super) const SORTED_RANK_INDEX_COMMENT: &str = "按集合与分值排序读取成员";
pub(super) const SORTED_EXPIRY_INDEX_COMMENT: &str = "按集合清理过期成员";

fn col(name: &'static str, definition: &str, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    }
}

/// 为已存在的 MySQL / TiDB 缓存表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    connection: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &CacheTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let indexes = specs(tables, dialect);
    let commented = |index: &crate::seaorm::sql::indexes::Index<'_>| CommentedIndex {
        name: index.name.clone(),
        unique: index.unique,
        columns: index.columns,
        comment: index.comment.unwrap_or_default(),
    };
    let specs = [
        TableComments {
            table: &tables.entries,
            comment: ENTRIES_TABLE_COMMENT,
            columns: vec![
                col("key", "VARBINARY(1100) NOT NULL", "缓存键，按字节比较"),
                col(
                    "kind",
                    "SMALLINT NOT NULL DEFAULT 0",
                    "条目类型，0 普通值 1 计数器",
                ),
                col("value", "MEDIUMBLOB NOT NULL", "普通值原始字节"),
                col("counter", "BIGINT NULL", "计数器当前值，仅计数器条目有值"),
                col(
                    "expires_at",
                    "BIGINT NULL",
                    "过期时刻，Unix 毫秒 UTC，NULL 表示永不过期",
                ),
                col(
                    "deadline_at",
                    "BIGINT NULL",
                    "写入时按 TTL 计算的硬过期时刻，Unix 毫秒 UTC",
                ),
                col(
                    "generation",
                    "BIGINT NOT NULL DEFAULT 0",
                    "写入时的命名空间代数，与元数据代数不一致即失效",
                ),
            ],
            indexes: vec![commented(&indexes[0])],
        },
        TableComments {
            table: &tables.locks,
            comment: LOCKS_TABLE_COMMENT,
            columns: vec![
                col("key", "VARBINARY(1100) NOT NULL", "锁键，按字节比较"),
                col(
                    "owner",
                    "VARCHAR(64) NOT NULL",
                    "持有者标识，解锁与续期时校验",
                ),
                col("expires_at", "BIGINT NOT NULL", "锁到期时刻，Unix 毫秒 UTC"),
            ],
            indexes: vec![commented(&indexes[1])],
        },
        TableComments {
            table: &tables.meta,
            comment: META_TABLE_COMMENT,
            columns: vec![
                col("namespace", "VARCHAR(128) NOT NULL", "缓存命名空间"),
                col(
                    "generation",
                    "BIGINT NOT NULL DEFAULT 0",
                    "命名空间代数，清空命名空间时递增使旧条目失效",
                ),
            ],
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.sorted_sets,
            comment: SORTED_SETS_TABLE_COMMENT,
            columns: vec![
                col(
                    "set_key",
                    "VARBINARY(512) NOT NULL",
                    "有序集合键，按字节比较",
                ),
                col("member", "VARBINARY(512) NOT NULL", "集合成员，按字节比较"),
                col("score", "BIGINT NOT NULL", "成员分值，按分值排序"),
                col(
                    "expires_at",
                    "BIGINT NULL",
                    "成员过期时刻，Unix 毫秒 UTC，NULL 表示不过期",
                ),
            ],
            indexes: vec![commented(&indexes[2]), commented(&indexes[3])],
        },
    ];
    for spec in &specs {
        comments::ensure(connection, dialect, spec).await?;
    }
    Ok(())
}

pub(super) struct CacheCommentsMigration {
    pub(super) tables: CacheTables,
}

impl crate::seaorm::sea_orm_migration::MigrationName for CacheCommentsMigration {
    fn name(&self) -> &str {
        "m20261220_000004_kxed_cache_comments"
    }
}

#[crate::seaorm::sea_orm_migration::async_trait::async_trait]
impl crate::seaorm::sea_orm_migration::MigrationTrait for CacheCommentsMigration {
    async fn up(
        &self,
        manager: &crate::seaorm::sea_orm_migration::SchemaManager,
    ) -> Result<(), DbErr> {
        let db = manager.get_connection();
        let dialect = crate::seaorm::dialect(db).await?;
        ensure_comments(db, dialect, &self.tables).await
    }

    async fn down(
        &self,
        _manager: &crate::seaorm::sea_orm_migration::SchemaManager,
    ) -> Result<(), DbErr> {
        Ok(())
    }
}
