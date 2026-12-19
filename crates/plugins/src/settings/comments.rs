//! 设置组与特性开关表在 MySQL / TiDB 上的中文表、列与索引注释。

use crate::seaorm::sea_orm::{ConnectionTrait, DbErr};
use crate::seaorm::sql::comments::{self, CommentedColumn, TableComments};
use crate::seaorm::SqlDialect;
use crate::settings::flags::{MAX_FEATURE_NAME_BYTES, MAX_SCOPE_BYTES};
use crate::settings::groups::store::NAME_BYTES;
use crate::settings::tables::SettingsTables;

pub(crate) const SETTINGS_TABLE_COMMENT: &str =
    "动态设置组：每个组名一行，存放 JSON 配置与乐观锁版本";
pub(crate) const FEATURES_TABLE_COMMENT: &str = "特性开关覆盖：按开关名与作用域强制开启或关闭";
pub(crate) const WRITE_LOCK_TABLE_COMMENT: &str =
    "特性开关写入锁：单行行锁，串行化多进程对覆盖表的写入";

/// 为已存在的 MySQL / TiDB 设置表补齐表与列注释；其余方言直接返回。
pub(crate) async fn ensure_comments(
    db: &impl ConnectionTrait,
    dialect: SqlDialect,
    tables: &SettingsTables,
) -> Result<(), DbErr> {
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let specs = [
        TableComments {
            table: &tables.settings,
            comment: SETTINGS_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "name",
                    definition: format!("VARCHAR({NAME_BYTES}) NOT NULL"),
                    comment: "设置组名称，主键",
                },
                CommentedColumn {
                    name: "payload",
                    definition: "TEXT NOT NULL".into(),
                    comment: "设置组 JSON 内容",
                },
                CommentedColumn {
                    name: "version",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "乐观锁版本号，每次保存递增",
                },
                CommentedColumn {
                    name: "updated_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "最近保存时刻，Unix 毫秒 UTC",
                },
            ],
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.features,
            comment: FEATURES_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "feature",
                    definition: format!("VARCHAR({MAX_FEATURE_NAME_BYTES}) NOT NULL"),
                    comment: "特性开关名称",
                },
                CommentedColumn {
                    name: "scope",
                    definition: format!("VARCHAR({MAX_SCOPE_BYTES}) NOT NULL"),
                    comment: "覆盖作用域，空字符串表示全局",
                },
                CommentedColumn {
                    name: "active",
                    definition: "INT NOT NULL".into(),
                    comment: "是否强制开启，1 开启 0 关闭",
                },
                CommentedColumn {
                    name: "updated_at",
                    definition: "BIGINT NOT NULL".into(),
                    comment: "最近写入时刻，Unix 毫秒 UTC",
                },
            ],
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.features_write_lock,
            comment: WRITE_LOCK_TABLE_COMMENT,
            columns: vec![
                CommentedColumn {
                    name: "id",
                    definition: "INT NOT NULL".into(),
                    comment: "固定为 1 的全局写入锁行",
                },
                CommentedColumn {
                    name: "revision",
                    definition: "INT NOT NULL".into(),
                    comment: "每次覆盖写入翻转，用于检测跨进程写冲突",
                },
            ],
            indexes: Vec::new(),
        },
    ];
    for spec in &specs {
        comments::ensure(db, dialect, spec).await?;
    }
    Ok(())
}

#[cfg(feature = "seaorm-migration")]
mod migration {
    use super::{ensure_comments, SettingsTables};
    use crate::seaorm::sea_orm::DbErr;
    use crate::seaorm::sea_orm_migration::async_trait::async_trait;
    use crate::seaorm::sea_orm_migration::{MigrationName, MigrationTrait, SchemaManager};

    pub(crate) struct SettingsCommentsMigration {
        pub(crate) tables: SettingsTables,
        pub(crate) migration_name: String,
    }

    impl MigrationName for SettingsCommentsMigration {
        fn name(&self) -> &str {
            &self.migration_name
        }
    }

    #[async_trait]
    impl MigrationTrait for SettingsCommentsMigration {
        async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
            self.tables
                .validate()
                .map_err(|err| DbErr::Custom(err.to_string()))?;
            let db = manager.get_connection();
            let dialect = crate::seaorm::dialect(db).await?;
            ensure_comments(db, dialect, &self.tables).await
        }

        async fn down(&self, _manager: &SchemaManager) -> Result<(), DbErr> {
            Ok(())
        }
    }
}

#[cfg(feature = "seaorm-migration")]
pub(crate) use migration::SettingsCommentsMigration;

#[cfg(feature = "seaorm-migration")]
pub(crate) fn comments_migration(
    tables: SettingsTables,
) -> Box<dyn crate::seaorm::sea_orm_migration::MigrationTrait> {
    let migration_name = if tables == SettingsTables::default() {
        "m20261220_000002_kxed_settings_comments".to_owned()
    } else {
        format!("m20261220_000002_{}_comments", tables.settings)
    };
    Box::new(SettingsCommentsMigration {
        tables,
        migration_name,
    })
}
