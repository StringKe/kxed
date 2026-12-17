mod client_admin;
mod clients;
mod ddl;
mod device;
mod evolve;
mod logout;
#[cfg(feature = "seaorm-migration")]
mod migration;
mod schema;
mod tokens;

#[cfg(feature = "seaorm-migration")]
pub use migration::{oauth_provider_migrations, oauth_provider_migrations_with_tables};

use super::{
    AuthCodeConsumeResult, DevicePollResult, OAuthProviderStore, OAuthProviderTables,
    ProviderStoreFuture, RefreshConsumeResult,
};
use crate::auth::provider::{
    LogoutDeliveryJob, LogoutDeliveryStatus, OAuthProviderError, StoredAuthCode, StoredClient,
    StoredConsent, StoredDeviceCode, StoredToken,
};
use kxed_core::audit::ActorIdKind;
use sea_orm::{DatabaseConnection, DbErr, Value};
use time::OffsetDateTime;

/// 基于 SeaORM（SQLite / PostgreSQL / MySQL / TiDB）的持久化 OAuth 2.1 / OIDC 服务端存储。
#[derive(Clone)]
pub struct SqlOAuthProviderStore {
    db: DatabaseConnection,
    tables: OAuthProviderTables,
    actor_id: ActorIdKind,
}

impl std::fmt::Debug for SqlOAuthProviderStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqlOAuthProviderStore")
            .field("tables", &self.tables)
            .finish()
    }
}

impl SqlOAuthProviderStore {
    /// 使用默认表名构造 SQL 存储。
    pub fn new(db: DatabaseConnection) -> Self {
        Self::with_tables(db, OAuthProviderTables::default(), ActorIdKind::BigInt)
    }

    /// 使用自定义物理表名与审计操作者 ID 类型构造 SQL 存储。
    pub fn with_tables(
        db: DatabaseConnection,
        tables: OAuthProviderTables,
        actor_id: ActorIdKind,
    ) -> Self {
        Self {
            db,
            tables,
            actor_id,
        }
    }

    /// 返回当前生效的物理表配置。
    pub fn tables(&self) -> &OAuthProviderTables {
        &self.tables
    }

    /// 幂等创建 6 张核心表及增量列/索引（表与列带中文注释、标准 9 审计列、UTC `DATETIME(6)`）。
    pub async fn ensure_schema(&self) -> Result<(), OAuthProviderError> {
        schema::migrate(&self.db, &self.tables, self.actor_id).await
    }
}

impl OAuthProviderStore for SqlOAuthProviderStore {
    fn upsert_client<'a>(&'a self, client: StoredClient) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { clients::upsert_client(&self.db, &self.tables, client).await })
    }

    fn find_client<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredClient>> {
        Box::pin(async move { clients::find_client(&self.db, &self.tables, client_id).await })
    }

    fn list_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(async move { client_admin::list_clients(&self.db, &self.tables).await })
    }

    fn delete_client<'a>(&'a self, client_id: &'a str) -> ProviderStoreFuture<'a, bool> {
        Box::pin(
            async move { client_admin::delete_client(&self.db, &self.tables, client_id).await },
        )
    }

    fn touch_client_used<'a>(
        &'a self,
        client_id: &'a str,
        secret_id: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            client_admin::touch_client_used(&self.db, &self.tables, client_id, secret_id, now).await
        })
    }

    fn list_backchannel_logout_clients(&self) -> ProviderStoreFuture<'_, Vec<StoredClient>> {
        Box::pin(
            async move { clients::list_backchannel_logout_clients(&self.db, &self.tables).await },
        )
    }

    fn save_auth_code<'a>(&'a self, code: StoredAuthCode) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { tokens::save_auth_code(&self.db, &self.tables, code).await })
    }

    fn consume_auth_code<'a>(
        &'a self,
        code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, AuthCodeConsumeResult> {
        Box::pin(
            async move { tokens::consume_auth_code(&self.db, &self.tables, code_hash, now).await },
        )
    }

    fn save_token<'a>(&'a self, token: StoredToken) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { tokens::save_token(&self.db, &self.tables, token).await })
    }

    fn find_token<'a>(
        &'a self,
        token_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredToken>> {
        Box::pin(async move { tokens::find_token(&self.db, &self.tables, token_hash).await })
    }

    fn consume_refresh_token<'a>(
        &'a self,
        token_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, RefreshConsumeResult> {
        Box::pin(async move {
            tokens::consume_refresh_token(&self.db, &self.tables, token_hash, now).await
        })
    }

    fn revoke_token<'a>(&'a self, token_hash: &'a str, now: i64) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move { tokens::revoke_token(&self.db, &self.tables, token_hash, now).await })
    }

    fn revoke_grant<'a>(&'a self, grant_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { tokens::revoke_grant(&self.db, &self.tables, grant_id, now).await })
    }

    fn revoke_family<'a>(&'a self, family_id: &'a str, now: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { tokens::revoke_family(&self.db, &self.tables, family_id, now).await })
    }

    fn revoke_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move {
            client_admin::revoke_client_tokens(&self.db, &self.tables, client_id, now).await
        })
    }

    fn revoke_client_subject_tokens<'a>(
        &'a self,
        client_id: &'a str,
        subject: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move {
            client_admin::revoke_client_subject_tokens(
                &self.db,
                &self.tables,
                client_id,
                subject,
                now,
            )
            .await
        })
    }

    fn list_client_tokens<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<StoredToken>> {
        Box::pin(async move {
            client_admin::list_client_tokens(&self.db, &self.tables, client_id, now).await
        })
    }

    fn list_client_active_subjects<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move {
            client_admin::list_client_active_subjects(&self.db, &self.tables, client_id, now).await
        })
    }

    fn active_clients_for_subject<'a>(
        &'a self,
        subject: &'a str,
        sid: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, Vec<String>> {
        Box::pin(async move {
            tokens::active_clients_for_subject(&self.db, &self.tables, subject, sid).await
        })
    }

    fn save_consent<'a>(&'a self, consent: StoredConsent) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { clients::save_consent(&self.db, &self.tables, consent).await })
    }

    fn find_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredConsent>> {
        Box::pin(
            async move { clients::find_consent(&self.db, &self.tables, subject, client_id).await },
        )
    }

    fn list_client_consents<'a>(
        &'a self,
        client_id: &'a str,
    ) -> ProviderStoreFuture<'a, Vec<StoredConsent>> {
        Box::pin(async move {
            client_admin::list_client_consents(&self.db, &self.tables, client_id).await
        })
    }

    fn revoke_consent<'a>(
        &'a self,
        subject: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move {
            client_admin::revoke_consent(&self.db, &self.tables, subject, client_id, now).await
        })
    }

    fn revoke_client_consents<'a>(
        &'a self,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move {
            client_admin::revoke_client_consents(&self.db, &self.tables, client_id, now).await
        })
    }

    fn save_device_code<'a>(&'a self, device: StoredDeviceCode) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { device::save_device_code(&self.db, &self.tables, device).await })
    }

    fn find_device_by_user_code<'a>(
        &'a self,
        user_code_hash: &'a str,
    ) -> ProviderStoreFuture<'a, Option<StoredDeviceCode>> {
        Box::pin(async move {
            device::find_device_by_user_code(&self.db, &self.tables, user_code_hash).await
        })
    }

    fn approve_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        subject: &'a str,
        sid: Option<&'a str>,
        auth_time: i64,
        acr: Option<&'a str>,
        amr: Vec<String>,
        tenant: Option<&'a str>,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move {
            device::approve_device_code(
                &self.db,
                &self.tables,
                user_code_hash,
                subject,
                sid,
                auth_time,
                acr,
                amr,
                tenant,
                now,
            )
            .await
        })
    }

    fn deny_device_code<'a>(
        &'a self,
        user_code_hash: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, bool> {
        Box::pin(async move {
            device::deny_device_code(&self.db, &self.tables, user_code_hash, now).await
        })
    }

    fn poll_device_code<'a>(
        &'a self,
        device_code_hash: &'a str,
        client_id: &'a str,
        now: i64,
    ) -> ProviderStoreFuture<'a, DevicePollResult> {
        Box::pin(async move {
            device::poll_device_code(&self.db, &self.tables, device_code_hash, client_id, now).await
        })
    }

    fn enqueue_logout_delivery<'a>(
        &'a self,
        job: LogoutDeliveryJob,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move { logout::enqueue_logout(&self.db, &self.tables, job).await })
    }

    fn due_logout_deliveries<'a>(
        &'a self,
        now: i64,
        limit: usize,
    ) -> ProviderStoreFuture<'a, Vec<LogoutDeliveryJob>> {
        Box::pin(async move { logout::due_logouts(&self.db, &self.tables, now, limit).await })
    }

    fn update_logout_delivery<'a>(
        &'a self,
        jti: &'a str,
        status: LogoutDeliveryStatus,
        attempts: u32,
        next_attempt_at: i64,
        last_error: Option<&'a str>,
    ) -> ProviderStoreFuture<'a, ()> {
        Box::pin(async move {
            logout::update_logout(
                &self.db,
                &self.tables,
                jti,
                status,
                attempts,
                next_attempt_at,
                last_error,
            )
            .await
        })
    }

    fn purge_expired<'a>(&'a self, before: i64) -> ProviderStoreFuture<'a, u64> {
        Box::pin(async move { logout::purge_expired(&self.db, &self.tables, before).await })
    }
}

pub(super) fn unavailable(error: DbErr) -> OAuthProviderError {
    OAuthProviderError::storage_unavailable(error.to_string())
}

pub(super) fn ts_val(unix_secs: i64) -> Value {
    let dt = OffsetDateTime::from_unix_timestamp(unix_secs).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    Value::from(dt)
}

pub(super) fn opt_ts_val(unix_secs: Option<i64>) -> Value {
    let dt = unix_secs.map(|secs| {
        OffsetDateTime::from_unix_timestamp(secs).unwrap_or(OffsetDateTime::UNIX_EPOCH)
    });
    Value::from(dt)
}

pub(super) fn row_ts(row: &sea_orm::QueryResult, col: &str) -> Result<i64, OAuthProviderError> {
    let dt: OffsetDateTime = row.try_get("", col).map_err(unavailable)?;
    Ok(dt.unix_timestamp())
}

pub(super) fn row_opt_ts(
    row: &sea_orm::QueryResult,
    col: &str,
) -> Result<Option<i64>, OAuthProviderError> {
    let dt: Option<OffsetDateTime> = row.try_get("", col).map_err(unavailable)?;
    Ok(dt.map(|value| value.unix_timestamp()))
}

pub(super) fn next_snowflake_id() -> i64 {
    kxed_utils::id::next_id_i64()
}

#[cfg(all(test, feature = "seaorm-sqlite"))]
pub(crate) fn create_statements_for_test(
    dialect: crate::seaorm::SqlDialect,
    tables: &OAuthProviderTables,
    actor_id: kxed_core::audit::ActorIdKind,
) -> Vec<String> {
    schema::create_statements(dialect, tables, actor_id)
}
