//! 检索同步 outbox、死信与重建进度表在 MySQL / TiDB 上的中文表、列与索引注释。

use super::schema::specs;
use super::tables::SearchSyncTables;
use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use crate::seaorm::SqlDialect;

pub(super) const OUTBOX_TABLE_COMMENT: &str = "检索同步 outbox：待同步到检索引擎的条目队列";
pub(super) const DEAD_LETTER_TABLE_COMMENT: &str = "检索同步死信：重试耗尽或不可同步的条目";
pub(super) const PROGRESS_TABLE_COMMENT: &str = "检索重建进度：记录索引重建的断点与状态";

pub(super) const OUTBOX_CLAIM_INDEX_COMMENT: &str = "按主键顺序领取待同步 outbox 并跳过未到期租约";
pub(super) const OUTBOX_KEY_INDEX_COMMENT: &str = "按索引与业务键查询待同步记录";
pub(super) const OUTBOX_OWNER_INDEX_COMMENT: &str = "按实例查询已领取的同步任务";
pub(super) const DEAD_LETTER_INDEX_COMMENT: &str = "按索引查看死信";

fn col(name: &'static str, definition: &str, comment: &'static str) -> CommentedColumn {
    CommentedColumn {
        name,
        definition: definition.into(),
        comment,
    }
}

/// 为已存在的 MySQL / TiDB 检索同步表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &SearchSyncTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let indexes = specs(tables);
    let commented = |index: &crate::seaorm::sql::indexes::Index<'_>| CommentedIndex {
        name: index.name.clone(),
        unique: index.unique,
        columns: index.columns,
        comment: index.comment.unwrap_or_default(),
    };
    let specs = [
        TableComments {
            table: &tables.outbox,
            comment: OUTBOX_TABLE_COMMENT,
            columns: vec![
                col("id", "BIGINT NOT NULL", "同步任务 ID（雪花编号）"),
                col("index_name", "VARCHAR(128) NOT NULL", "目标索引名称"),
                col("item_key", "VARCHAR(255) NOT NULL", "被同步条目的业务键"),
                col("created_at", "BIGINT NOT NULL", "入队时刻，Unix 毫秒 UTC"),
                col(
                    "lease_owner",
                    "VARCHAR(96) NULL",
                    "当前领取同步任务的实例标识",
                ),
                col(
                    "lease_until",
                    "BIGINT NOT NULL DEFAULT 0",
                    "领取租约到期时刻，Unix 毫秒 UTC",
                ),
                col("attempts", "INT NOT NULL DEFAULT 0", "已尝试同步次数"),
                col("last_error", "VARCHAR(512) NULL", "最近一次同步错误"),
            ],
            indexes: vec![
                commented(&indexes[0]),
                commented(&indexes[1]),
                commented(&indexes[2]),
            ],
        },
        TableComments {
            table: &tables.dead_letter,
            comment: DEAD_LETTER_TABLE_COMMENT,
            columns: vec![
                col("id", "BIGINT NOT NULL", "死信记录 ID（雪花编号）"),
                col("index_name", "VARCHAR(128) NOT NULL", "目标索引名称"),
                col("item_key", "VARCHAR(255) NOT NULL", "被同步条目的业务键"),
                col("seq", "BIGINT NOT NULL", "原 outbox 记录序号"),
                col("reason", "VARCHAR(512) NOT NULL", "进入死信的原因"),
                col("attempts", "INT NOT NULL", "最终尝试次数"),
                col(
                    "failed_at",
                    "BIGINT NOT NULL",
                    "最终失败时刻，Unix 毫秒 UTC",
                ),
            ],
            indexes: vec![commented(&indexes[3])],
        },
        TableComments {
            table: &tables.progress,
            comment: PROGRESS_TABLE_COMMENT,
            columns: vec![
                col(
                    "target_index",
                    "VARCHAR(160) NOT NULL",
                    "本次重建的目标索引名称，主键",
                ),
                col("index_name", "VARCHAR(128) NOT NULL", "数据来源索引名称"),
                col(
                    "last_key",
                    "VARCHAR(255) NULL",
                    "最近导入到的业务键，用于断点续导",
                ),
                col("started_seq", "BIGINT NOT NULL", "重建开始时的 outbox 序号"),
                col("rows_done", "BIGINT NOT NULL", "已导入的行数"),
                col(
                    "state",
                    "VARCHAR(16) NOT NULL",
                    "导入状态（running/completed 等）",
                ),
                col(
                    "updated_at",
                    "BIGINT NOT NULL",
                    "最近更新时刻，Unix 毫秒 UTC",
                ),
                col(
                    "previous_index",
                    "VARCHAR(160) NULL",
                    "切换前使用的旧索引名称",
                ),
            ],
            indexes: Vec::new(),
        },
    ];
    for spec in &specs {
        comments::ensure(db, dialect, spec).await?;
    }
    Ok(())
}
