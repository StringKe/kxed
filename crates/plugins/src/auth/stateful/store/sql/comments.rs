use super::schema::specs;
use super::{dialect, unavailable, AuthTables};
use crate::auth::AuthError;
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use kxed_core::audit::{audit_column_parts, ActorIdKind};
use sea_orm::DatabaseConnection;

pub(super) const SUBJECTS_TABLE_COMMENT: &str = "账户主体：每个命名空间下的登录账户一行";
pub(super) const RECORDS_TABLE_COMMENT: &str = "账户会话记录：每行代表一个浏览器设备的登录会话";

pub(super) async fn ensure_comments(
    database: &DatabaseConnection,
    kind: ActorIdKind,
    tables: &AuthTables,
) -> Result<(), AuthError> {
    if database.get_database_backend() != sea_orm::DbBackend::MySql {
        return Ok(());
    }
    let dialect = dialect(database).await?;
    if !dialect.is_mysql_family() {
        return Ok(());
    }
    let audit: Vec<CommentedColumn> = audit_column_parts(dialect, kind)
        .into_iter()
        .map(|part| CommentedColumn {
            name: part.name,
            definition: part.definition,
            comment: part.comment,
        })
        .collect();
    let mut subject_columns = vec![
        CommentedColumn {
            name: "namespace",
            definition: "VARCHAR(64) NOT NULL".into(),
            comment: "账户所属命名空间",
        },
        CommentedColumn {
            name: "account",
            definition: "VARCHAR(64) NOT NULL".into(),
            comment: "登录账号名",
        },
    ];
    subject_columns.extend(audit.iter().cloned());
    let mut record_columns = vec![
        CommentedColumn {
            name: "namespace",
            definition: "VARCHAR(64) NOT NULL".into(),
            comment: "会话所属命名空间",
        },
        CommentedColumn {
            name: "id",
            definition: "VARCHAR(32) NOT NULL".into(),
            comment: "会话 ID",
        },
        CommentedColumn {
            name: "account",
            definition: "VARCHAR(64) NOT NULL".into(),
            comment: "会话所属登录账号名",
        },
        CommentedColumn {
            name: "device",
            definition: "VARCHAR(128) NOT NULL".into(),
            comment: "登录设备标识",
        },
        CommentedColumn {
            name: "expires_at",
            definition: "BIGINT NOT NULL".into(),
            comment: "会话绝对过期时刻，Unix 秒 UTC",
        },
        CommentedColumn {
            name: "idle_secs",
            definition: "BIGINT NOT NULL".into(),
            comment: "会话空闲超时秒数",
        },
        CommentedColumn {
            name: "last_seen_at",
            definition: "BIGINT NOT NULL".into(),
            comment: "会话最近活跃时刻，Unix 秒 UTC",
        },
        CommentedColumn {
            name: "cookie_id",
            definition: "VARCHAR(256) NULL".into(),
            comment: "会话 Cookie 标识，NULL 表示未绑定",
        },
        CommentedColumn {
            name: "body",
            definition: "TEXT NOT NULL".into(),
            comment: "会话业务数据 JSON",
        },
    ];
    record_columns.extend(audit);
    let boundaries = specs(tables);
    let specs = [
        TableComments {
            table: &tables.subjects,
            comment: SUBJECTS_TABLE_COMMENT,
            columns: subject_columns,
            indexes: Vec::new(),
        },
        TableComments {
            table: &tables.records,
            comment: RECORDS_TABLE_COMMENT,
            columns: record_columns,
            indexes: vec![
                CommentedIndex {
                    name: boundaries[0].name.clone(),
                    unique: boundaries[0].unique,
                    columns: boundaries[0].columns,
                    comment: boundaries[0].comment.unwrap_or_default(),
                },
                CommentedIndex {
                    name: boundaries[1].name.clone(),
                    unique: boundaries[1].unique,
                    columns: boundaries[1].columns,
                    comment: boundaries[1].comment.unwrap_or_default(),
                },
            ],
        },
    ];
    for spec in &specs {
        comments::ensure(database, dialect, spec)
            .await
            .map_err(unavailable)?;
    }
    Ok(())
}
