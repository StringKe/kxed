use super::ddl::{audit_cols_sql, cc, push_table};
use super::unavailable;
use crate::auth::provider::{OAuthProviderError, OAuthProviderTables};
use crate::seaorm::{dialect, lock_for_ddl_named, schema_current, SqlDialect};
use kxed_core::audit::{timestamp_type, ActorIdKind};
use sea_orm::{ConnectionTrait, DatabaseConnection, DbErr, TransactionTrait};

/// 幂等建表与探针：表结构就绪时跳过 DDL，PostgreSQL 下用 advisory lock 串行建表。
pub(super) async fn migrate(
    database: &DatabaseConnection,
    tables: &OAuthProviderTables,
    actor_id: ActorIdKind,
) -> Result<(), OAuthProviderError> {
    tables.validate()?;
    let probes = [
        format!(
            "SELECT id, client_id, client_secret_hash, client_type, description, logo_uri, \
             client_uri, policy_uri, allowed_claims_json, allowed_app_roles_json, secrets_json, \
             last_used_at, created_at FROM {} WHERE 1 = 0",
            tables.clients
        ),
        format!(
            "SELECT id, code_hash, grant_id, expires_at, consumed_at FROM {} WHERE 1 = 0",
            tables.auth_codes
        ),
        format!(
            "SELECT id, token_hash, token_kind, family_id, revoked_at FROM {} WHERE 1 = 0",
            tables.tokens
        ),
        format!(
            "SELECT id, subject, client_id, granted_scopes FROM {} WHERE 1 = 0",
            tables.consents
        ),
        format!(
            "SELECT id, device_code_hash, user_code_hash, status FROM {} WHERE 1 = 0",
            tables.device_codes
        ),
        format!(
            "SELECT id, jti, status, next_attempt_at FROM {} WHERE 1 = 0",
            tables.logout_deliveries
        ),
    ];
    if schema_current(database, &probes, &[] as &[&str])
        .await
        .map_err(unavailable)?
    {
        return Ok(());
    }
    let sql_dialect = dialect(database).await.map_err(unavailable)?;
    if sql_dialect == SqlDialect::Postgres {
        let txn = database.begin().await.map_err(unavailable)?;
        let lock_key = format!("auth_oauth_provider:{}", tables.clients);
        lock_for_ddl_named(&txn, &lock_key)
            .await
            .map_err(unavailable)?;
        ensure_schema(&txn, sql_dialect, tables, actor_id)
            .await
            .map_err(unavailable)?;
        txn.commit().await.map_err(unavailable)
    } else {
        ensure_schema(database, sql_dialect, tables, actor_id)
            .await
            .map_err(unavailable)
    }
}

pub(super) async fn ensure_schema(
    connection: &impl ConnectionTrait,
    sql_dialect: SqlDialect,
    tables: &OAuthProviderTables,
    actor_id: ActorIdKind,
) -> Result<(), DbErr> {
    crate::seaorm::sql::execute_statements(
        connection,
        &create_statements(sql_dialect, tables, actor_id),
    )
    .await?;
    super::evolve::evolve_schema(connection, sql_dialect, tables).await
}

/// 生成 6 张表的 DDL：每表带中文表/列注释、标准 9 审计列、UTC `DATETIME(6)` / `TIMESTAMPTZ` 及跨方言索引。
pub(crate) fn create_statements(
    sql_dialect: SqlDialect,
    tables: &OAuthProviderTables,
    actor_id: ActorIdKind,
) -> Vec<String> {
    let mut stmts = Vec::with_capacity(18);
    let ts = timestamp_type(sql_dialect);
    let mysql = sql_dialect.is_mysql_family();
    let (pk, opts) = crate::seaorm::sql::snowflake_pk(sql_dialect);
    let audit = audit_cols_sql(sql_dialect, actor_id);
    push_table(
        &mut stmts,
        mysql,
        opts,
        &tables.clients,
        "OAuth 2.1 / OIDC 客户端登记表",
        &format!(
            "{pk}{}, client_id VARCHAR(128) NOT NULL{}, client_name VARCHAR(255) NOT NULL{}, \
             client_secret_hash VARCHAR(128) NULL{}, is_confidential SMALLINT NOT NULL DEFAULT 0{}, \
             is_active SMALLINT NOT NULL DEFAULT 1{}, skip_consent SMALLINT NOT NULL DEFAULT 0{}, \
             access_token_format VARCHAR(16) NULL{}, redirect_uris_json TEXT NOT NULL{}, \
             post_logout_redirect_uris_json TEXT NOT NULL{}, grant_types_json TEXT NOT NULL{}, \
             response_types_json TEXT NOT NULL{}, allowed_scopes_json TEXT NOT NULL{}, \
             audiences_json TEXT NOT NULL{}, backchannel_logout_uri VARCHAR(512) NULL{}, \
             is_dynamic SMALLINT NOT NULL DEFAULT 0{}, \
             client_type VARCHAR(16) NOT NULL DEFAULT 'confidential'{}, \
             description VARCHAR(1024) NULL{}, logo_uri VARCHAR(512) NULL{}, \
             client_uri VARCHAR(512) NULL{}, policy_uri VARCHAR(512) NULL{}, \
             allowed_claims_json TEXT NULL{}, allowed_app_roles_json TEXT NULL{}, \
             secrets_json TEXT NULL{}, last_used_at {ts} NULL{}, {audit}",
            cc(mysql, "雪花主键"),
            cc(mysql, "客户端唯一标识"),
            cc(mysql, "客户端名称"),
            cc(mysql, "客户端密钥 SHA-256 哈希"),
            cc(mysql, "是否机密客户端"),
            cc(mysql, "是否启用"),
            cc(mysql, "第一方信任跳过同意页"),
            cc(mysql, "访问令牌格式 jwt/opaque"),
            cc(mysql, "回调 URI 精确列表 JSON"),
            cc(mysql, "登出回跳 URI 列表 JSON"),
            cc(mysql, "允许的授权模式 JSON"),
            cc(mysql, "允许的响应类型 JSON"),
            cc(mysql, "允许的 scope JSON"),
            cc(mysql, "受众 audience 列表 JSON"),
            cc(mysql, "后端登出回调地址"),
            cc(mysql, "是否动态注册"),
            cc(mysql, "客户端类型 confidential/public/device"),
            cc(mysql, "应用说明"),
            cc(mysql, "应用图标地址"),
            cc(mysql, "应用首页地址"),
            cc(mysql, "隐私政策地址"),
            cc(mysql, "允许下发的 claims 白名单 JSON"),
            cc(mysql, "允许下发的应用角色白名单 JSON"),
            cc(mysql, "多密钥哈希与宽限期列表 JSON"),
            cc(mysql, "客户端最近使用时刻 UTC"),
        ),
        &[(true, format!("uk_{}_cid", tables.clients), "client_id")],
    );
    push_table(
        &mut stmts,
        mysql,
        opts,
        &tables.auth_codes,
        "OAuth 2.1 一次性授权码表",
        &format!(
            "{pk}{}, code_hash VARCHAR(128) NOT NULL{}, grant_id VARCHAR(64) NOT NULL{}, \
             client_id VARCHAR(128) NOT NULL{}, subject VARCHAR(128) NOT NULL{}, \
             sid VARCHAR(128) NULL{}, redirect_uri VARCHAR(1024) NOT NULL{}, \
             scope VARCHAR(1024) NOT NULL{}, code_challenge VARCHAR(128) NOT NULL{}, \
             code_challenge_method VARCHAR(16) NOT NULL{}, nonce VARCHAR(256) NULL{}, \
             auth_time {ts} NOT NULL{}, acr VARCHAR(128) NULL{}, amr_json TEXT NOT NULL{}, \
             tenant VARCHAR(128) NULL{}, expires_at {ts} NOT NULL{}, consumed_at {ts} NULL{}, {audit}",
            cc(mysql, "雪花主键"),
            cc(mysql, "授权码 SHA-256 哈希"),
            cc(mysql, "授权链路 ID"),
            cc(mysql, "客户端 ID"),
            cc(mysql, "认证主体 ID"),
            cc(mysql, "宿主会话 ID"),
            cc(mysql, "精确回调 URI"),
            cc(mysql, "授予 scope"),
            cc(mysql, "PKCE 挑战串"),
            cc(mysql, "PKCE 方法 S256"),
            cc(mysql, "OIDC nonce"),
            cc(mysql, "认证时刻 UTC"),
            cc(mysql, "认证等级 acr"),
            cc(mysql, "认证方式 amr JSON"),
            cc(mysql, "租户标识 tid"),
            cc(mysql, "到期时刻 UTC"),
            cc(mysql, "原子消费时刻 UTC"),
        ),
        &[
            (true, format!("uk_{}_hash", tables.auth_codes), "code_hash"),
            (false, format!("idx_{}_exp", tables.auth_codes), "expires_at"),
        ],
    );
    push_table(
        &mut stmts,
        mysql,
        opts,
        &tables.tokens,
        "OAuth 2.1 访问与刷新令牌表",
        &format!(
            "{pk}{}, token_hash VARCHAR(128) NOT NULL{}, token_kind VARCHAR(16) NOT NULL{}, \
             grant_id VARCHAR(64) NOT NULL{}, family_id VARCHAR(64) NOT NULL{}, \
             parent_token_hash VARCHAR(128) NULL{}, client_id VARCHAR(128) NOT NULL{}, \
             subject VARCHAR(128) NULL{}, sid VARCHAR(128) NULL{}, scope VARCHAR(1024) NOT NULL{}, \
             audience_json TEXT NOT NULL{}, auth_time {ts} NULL{}, acr VARCHAR(128) NULL{}, \
             amr_json TEXT NOT NULL{}, tenant VARCHAR(128) NULL{}, issued_at {ts} NOT NULL{}, \
             expires_at {ts} NOT NULL{}, consumed_at {ts} NULL{}, revoked_at {ts} NULL{}, {audit}",
            cc(mysql, "雪花主键"),
            cc(mysql, "令牌或 jti 的 SHA-256 哈希"),
            cc(mysql, "令牌类型 access_jwt/access_opaque/refresh"),
            cc(mysql, "授权链路 ID"),
            cc(mysql, "刷新链族 ID"),
            cc(mysql, "父刷新令牌哈希"),
            cc(mysql, "客户端 ID"),
            cc(mysql, "认证主体 ID"),
            cc(mysql, "宿主会话 ID"),
            cc(mysql, "授予 scope"),
            cc(mysql, "受众 audience JSON"),
            cc(mysql, "认证时刻 UTC"),
            cc(mysql, "认证等级 acr"),
            cc(mysql, "认证方式 amr JSON"),
            cc(mysql, "租户标识 tid"),
            cc(mysql, "签发时刻 UTC"),
            cc(mysql, "到期时刻 UTC"),
            cc(mysql, "刷新轮换消费时刻 UTC"),
            cc(mysql, "吊销时刻 UTC"),
        ),
        &[
            (true, format!("uk_{}_hash", tables.tokens), "token_hash"),
            (false, format!("idx_{}_family", tables.tokens), "family_id"),
            (false, format!("idx_{}_grant", tables.tokens), "grant_id"),
            (false, format!("idx_{}_sub", tables.tokens), "subject, sid"),
            (false, format!("idx_{}_cid", tables.tokens), "client_id"),
            (
                false,
                format!("idx_{}_cid_sub", tables.tokens),
                "client_id, subject",
            ),
        ],
    );
    push_table(
        &mut stmts,
        mysql,
        opts,
        &tables.consents,
        "OAuth 2.1 用户同意记录表",
        &format!(
            "{pk}{}, subject VARCHAR(128) NOT NULL{}, client_id VARCHAR(128) NOT NULL{}, \
             granted_scopes TEXT NOT NULL{}, revoked_at {ts} NULL{}, {audit}",
            cc(mysql, "雪花主键"),
            cc(mysql, "授权主体 ID"),
            cc(mysql, "客户端 ID"),
            cc(mysql, "已同意 scope JSON"),
            cc(mysql, "撤销同意时刻 UTC"),
        ),
        &[
            (
                true,
                format!("uk_{}_sub_cid", tables.consents),
                "subject, client_id",
            ),
            (false, format!("idx_{}_cid", tables.consents), "client_id"),
        ],
    );
    push_table(
        &mut stmts,
        mysql,
        opts,
        &tables.device_codes,
        "RFC 8628 设备授权码表",
        &format!(
            "{pk}{}, device_code_hash VARCHAR(128) NOT NULL{}, user_code_hash VARCHAR(128) NOT NULL{}, \
             client_id VARCHAR(128) NOT NULL{}, scope VARCHAR(1024) NOT NULL{}, \
             status VARCHAR(16) NOT NULL{}, subject VARCHAR(128) NULL{}, sid VARCHAR(128) NULL{}, \
             auth_time {ts} NULL{}, acr VARCHAR(128) NULL{}, amr_json TEXT NOT NULL{}, \
             tenant VARCHAR(128) NULL{}, interval_secs BIGINT NOT NULL DEFAULT 5{}, \
             last_polled_at {ts} NULL{}, expires_at {ts} NOT NULL{}, consumed_at {ts} NULL{}, {audit}",
            cc(mysql, "雪花主键"),
            cc(mysql, "设备码 SHA-256 哈希"),
            cc(mysql, "规范化用户码 SHA-256 哈希"),
            cc(mysql, "客户端 ID"),
            cc(mysql, "申请 scope"),
            cc(mysql, "状态 pending/approved/denied/consumed"),
            cc(mysql, "批准主体 ID"),
            cc(mysql, "批准会话 ID"),
            cc(mysql, "认证时刻 UTC"),
            cc(mysql, "认证等级 acr"),
            cc(mysql, "认证方式 amr JSON"),
            cc(mysql, "租户标识 tid"),
            cc(mysql, "轮询间隔秒数"),
            cc(mysql, "上次轮询时刻 UTC"),
            cc(mysql, "到期时刻 UTC"),
            cc(mysql, "消费时刻 UTC"),
        ),
        &[
            (true, format!("uk_{}_dev", tables.device_codes), "device_code_hash"),
            (true, format!("uk_{}_usr", tables.device_codes), "user_code_hash"),
        ],
    );
    push_table(
        &mut stmts,
        mysql,
        opts,
        &tables.logout_deliveries,
        "OIDC 后端登出投递队列表",
        &format!(
            "{pk}{}, jti VARCHAR(64) NOT NULL{}, client_id VARCHAR(128) NOT NULL{}, \
             backchannel_logout_uri VARCHAR(512) NOT NULL{}, subject VARCHAR(128) NOT NULL{}, \
             sid VARCHAR(128) NULL{}, extra_claims_json TEXT NOT NULL{}, status VARCHAR(16) NOT NULL{}, \
             attempts INTEGER NOT NULL DEFAULT 0{}, next_attempt_at {ts} NOT NULL{}, \
             last_error VARCHAR(512) NULL{}, {audit}",
            cc(mysql, "雪花主键"),
            cc(mysql, "logout_token 唯一 jti"),
            cc(mysql, "客户端 ID"),
            cc(mysql, "后端登出回调地址"),
            cc(mysql, "登出主体 ID"),
            cc(mysql, "单会话 ID"),
            cc(mysql, "扩展声明 JSON"),
            cc(mysql, "投递状态 pending/delivered/failed"),
            cc(mysql, "已重试次数"),
            cc(mysql, "下次投递时刻 UTC"),
            cc(mysql, "最近错误摘要"),
        ),
        &[
            (true, format!("uk_{}_jti", tables.logout_deliveries), "jti"),
            (false, format!("idx_{}_due", tables.logout_deliveries), "status, next_attempt_at"),
        ],
    );
    stmts
}
