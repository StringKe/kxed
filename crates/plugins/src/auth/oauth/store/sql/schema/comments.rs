use super::specs;
use crate::auth::oauth::store::{
    MAX_EMAIL_BYTES, MAX_EXTERNAL_SUB_BYTES, MAX_PROVIDER_BYTES, MAX_SCOPE_BYTES,
    MAX_SUBJECT_BYTES, OAuthTables,
};
use crate::seaorm::SqlDialect;
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use sea_orm::{ConnectionTrait, DbErr};

pub(super) const IDENTITIES_TABLE_COMMENT: &str =
    "OAuth 身份绑定：每行记录一个外部 OAuth 提供方账号与本地账户主体的绑定关系";

/// 为已存在的 MySQL / TiDB 身份绑定表补齐表、列与索引注释；其余方言直接返回。
pub(super) async fn ensure_comments(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthTables,
) -> Result<(), DbErr> {
    if !sql_dialect.is_mysql_family() {
        return Ok(());
    }
    let indexes = specs(tables);
    let columns = vec![
        CommentedColumn {
            name: "id",
            definition: "BIGINT NOT NULL".into(),
            comment: "雪花主键，身份绑定记录内部身份",
        },
        CommentedColumn {
            name: "scope",
            definition: format!("VARCHAR({MAX_SCOPE_BYTES}) NOT NULL DEFAULT ''"),
            comment: "身份所属作用域，空字符串表示全局",
        },
        CommentedColumn {
            name: "provider",
            definition: format!("VARCHAR({MAX_PROVIDER_BYTES}) NOT NULL"),
            comment: "外部 OAuth 提供方名称",
        },
        CommentedColumn {
            name: "external_sub",
            definition: format!("VARCHAR({MAX_EXTERNAL_SUB_BYTES}) NOT NULL"),
            comment: "外部提供方返回的用户唯一标识",
        },
        CommentedColumn {
            name: "subject",
            definition: format!("VARCHAR({MAX_SUBJECT_BYTES}) NOT NULL"),
            comment: "绑定的本地账户主体标识",
        },
        CommentedColumn {
            name: "email",
            definition: format!("VARCHAR({MAX_EMAIL_BYTES}) NULL"),
            comment: "外部账号邮箱，NULL 表示未提供",
        },
        CommentedColumn {
            name: "email_verified",
            definition: "SMALLINT NOT NULL DEFAULT 0".into(),
            comment: "外部邮箱是否已验证，1 已验证 0 未验证",
        },
        CommentedColumn {
            name: "profile",
            definition: "TEXT NOT NULL".into(),
            comment: "外部账号资料 JSON",
        },
        CommentedColumn {
            name: "linked_at",
            definition: "BIGINT NOT NULL".into(),
            comment: "绑定创建时刻，Unix 秒 UTC",
        },
    ];
    let index_specs = indexes
        .iter()
        .map(|index| CommentedIndex {
            name: index.name.clone(),
            unique: index.unique,
            columns: index.columns,
            comment: index.comment.unwrap_or_default(),
        })
        .collect();
    let spec = TableComments {
        table: &tables.identities,
        comment: IDENTITIES_TABLE_COMMENT,
        columns,
        indexes: index_specs,
    };
    comments::ensure(connection, sql_dialect, &spec).await
}

#[cfg(feature = "seaorm-migration")]
use crate::seaorm::dialect;

#[cfg(feature = "seaorm-migration")]
pub(super) struct OAuthIdentitiesComments {
    pub(super) tables: OAuthTables,
    pub(super) migration_name: String,
}

#[cfg(feature = "seaorm-migration")]
impl sea_orm_migration::MigrationName for OAuthIdentitiesComments {
    fn name(&self) -> &str {
        &self.migration_name
    }
}

#[cfg(feature = "seaorm-migration")]
#[sea_orm_migration::async_trait::async_trait]
impl sea_orm_migration::MigrationTrait for OAuthIdentitiesComments {
    async fn up(&self, manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        self.tables
            .validate()
            .map_err(|err| DbErr::Custom(err.to_string()))?;
        let db = manager.get_connection();
        let sql_dialect = dialect(db).await?;
        ensure_comments(db, sql_dialect, &self.tables).await
    }

    async fn down(&self, _manager: &sea_orm_migration::SchemaManager) -> Result<(), DbErr> {
        Ok(())
    }
}
