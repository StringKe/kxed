//! OAuth 服务端表的启动期幂等建表：结构就绪时只补齐注释，否则加锁建表。

use super::schema::ensure_schema;
use super::unavailable;
use crate::auth::provider::{OAuthProviderError, OAuthProviderTables};
use crate::seaorm::{SqlDialect, dialect, lock_for_ddl_named, schema_current};
use kxed_core::audit::ActorIdKind;
use sea_orm::{DatabaseConnection, TransactionTrait};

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
            "SELECT id, jti, status, next_attempt_at, lease_owner, lease_until FROM {} WHERE 1 = 0",
            tables.logout_deliveries
        ),
    ];
    if schema_current(database, &probes, &[] as &[&str])
        .await
        .map_err(unavailable)?
    {
        let sql_dialect = dialect(database).await.map_err(unavailable)?;
        return super::comments::ensure_comments(database, sql_dialect, tables)
            .await
            .map_err(unavailable);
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
