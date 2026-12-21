//! OAuth 2.1 / OIDC 服务端表在 MySQL / TiDB 上的中文索引注释补齐。

use super::super::super::OAuthProviderTables;
use crate::seaorm::sql::comments::{self, CommentedColumn, CommentedIndex, TableComments};
use crate::seaorm::SqlDialect;
use sea_orm::{ConnectionTrait, DbErr};

/// 为已存在的 MySQL / TiDB OAuth 服务端表补齐表、索引与旧版英文列注释；其余列注释已随建表语句写入。
pub(super) async fn ensure_comments(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthProviderTables,
) -> Result<(), DbErr> {
    if !sql_dialect.is_mysql_family() {
        return Ok(());
    }
    let c = tables.clients.as_str();
    let a = tables.auth_codes.as_str();
    let t = tables.tokens.as_str();
    let s = tables.consents.as_str();
    let d = tables.device_codes.as_str();
    let l = tables.logout_deliveries.as_str();
    let idx =
        |name: String, unique: bool, columns: &'static str, comment: &'static str| CommentedIndex {
            name,
            unique,
            columns,
            comment,
        };
    let specs = [
        TableComments {
            table: c,
            comment: "OAuth 2.1 / OIDC 客户端登记表",
            columns: Vec::new(),
            indexes: vec![idx(
                format!("uk_{c}_cid"),
                true,
                "client_id",
                "客户端标识全局唯一",
            )],
        },
        TableComments {
            table: a,
            comment: "OAuth 2.1 一次性授权码表",
            columns: vec![CommentedColumn {
                name: "nonce",
                definition: "VARCHAR(256) NULL".into(),
                comment: "OIDC 登录请求携带的 nonce",
            }],
            indexes: vec![
                idx(
                    format!("uk_{a}_hash"),
                    true,
                    "code_hash",
                    "授权码哈希唯一，兑换时按它查码",
                ),
                idx(
                    format!("idx_{a}_exp"),
                    false,
                    "expires_at",
                    "按到期时刻清理过期授权码",
                ),
            ],
        },
        TableComments {
            table: t,
            comment: "OAuth 2.1 访问与刷新令牌表",
            columns: Vec::new(),
            indexes: vec![
                idx(
                    format!("uk_{t}_hash"),
                    true,
                    "token_hash",
                    "令牌哈希唯一，校验时按它查令牌",
                ),
                idx(
                    format!("idx_{t}_family"),
                    false,
                    "family_id",
                    "按刷新链族吊销整族令牌",
                ),
                idx(
                    format!("idx_{t}_grant"),
                    false,
                    "grant_id",
                    "按授权链路查询令牌",
                ),
                idx(
                    format!("idx_{t}_sub"),
                    false,
                    "subject, sid",
                    "按主体与会话查询令牌",
                ),
                idx(
                    format!("idx_{t}_cid"),
                    false,
                    "client_id",
                    "按客户端查询令牌",
                ),
                idx(
                    format!("idx_{t}_cid_sub"),
                    false,
                    "client_id, subject",
                    "按客户端与主体查询令牌",
                ),
            ],
        },
        TableComments {
            table: s,
            comment: "OAuth 2.1 用户同意记录表",
            columns: Vec::new(),
            indexes: vec![
                idx(
                    format!("uk_{s}_sub_cid"),
                    true,
                    "subject, client_id",
                    "同一主体对同一客户端只保留一条同意记录",
                ),
                idx(
                    format!("idx_{s}_cid"),
                    false,
                    "client_id",
                    "按客户端查询同意记录",
                ),
            ],
        },
        TableComments {
            table: d,
            comment: "RFC 8628 设备授权码表",
            columns: Vec::new(),
            indexes: vec![
                idx(
                    format!("uk_{d}_dev"),
                    true,
                    "device_code_hash",
                    "设备码哈希唯一，轮询时按它查",
                ),
                idx(
                    format!("uk_{d}_usr"),
                    true,
                    "user_code_hash",
                    "用户码哈希唯一，批准时按它查",
                ),
            ],
        },
        TableComments {
            table: l,
            comment: "OIDC 后端登出投递队列表",
            columns: Vec::new(),
            indexes: vec![
                idx(
                    format!("uk_{l}_jti"),
                    true,
                    "jti",
                    "logout_token jti 唯一，防止重复入队",
                ),
                idx(
                    format!("idx_{l}_due"),
                    false,
                    "status, next_attempt_at",
                    "按状态与下次尝试时刻领取到期投递",
                ),
                idx(
                    format!("idx_{l}_lease"),
                    false,
                    "status, lease_until",
                    "按状态与租约到期时刻抢占未锁定或租约过期的投递任务",
                ),
            ],
        },
    ];
    for spec in &specs {
        comments::ensure(connection, sql_dialect, spec).await?;
    }
    Ok(())
}
