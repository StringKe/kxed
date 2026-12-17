use super::SqlEntityStore;
use crate::auth::engine::store::{generate_authority_id, normalize_authority_id, now_utc_us};
use kxed_core::auth::AuthzError;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value as SeaValue};

pub(super) const AUTHZ_SYNC_STATE_KEY: &str = "hub";
pub(super) const AUTHZ_SELF_AUTHORITY_KEY: &str = "authority";

impl SqlEntityStore {
    /// 对存量 `kxed_auth_sync_state` 表幂等补齐 `authority_id` 列（兼容 SQLite / PostgreSQL / MySQL / TiDB）。
    pub(super) async fn ensure_sync_state_column(
        &self,
        backend: DbBackend,
    ) -> Result<(), AuthzError> {
        let sync_state = self.tables.sync_state_table();
        match backend {
            DbBackend::Sqlite => {
                let rows = self
                    .db
                    .query_all_raw(Statement::from_string(
                        backend,
                        format!("PRAGMA table_info({sync_state})"),
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!(
                            "failed to inspect {sync_state} columns: {err}"
                        ))
                    })?;
                let exists = rows.iter().any(|row| {
                    row.try_get::<String>("", "name")
                        .is_ok_and(|name| name == "authority_id")
                });
                if !exists {
                    let sql = format!(
                        "ALTER TABLE {sync_state} ADD COLUMN authority_id VARCHAR(64) NULL"
                    );
                    self.db
                        .execute_raw(Statement::from_string(backend, sql))
                        .await
                        .map_err(|err| {
                            AuthzError::Unavailable(format!(
                                "failed to add authority_id column on {sync_state}: {err}"
                            ))
                        })?;
                }
            }
            DbBackend::MySql => {
                let exists_sql = "SELECT COUNT(*) AS cnt FROM information_schema.columns \
                                  WHERE table_schema = DATABASE() AND table_name = ? AND column_name = ?";
                let row = self
                    .db
                    .query_one_raw(Statement::from_sql_and_values(
                        backend,
                        exists_sql,
                        vec![
                            SeaValue::from(sync_state.clone()),
                            SeaValue::from("authority_id".to_owned()),
                        ],
                    ))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!(
                            "failed to check authority_id column on {sync_state}: {err}"
                        ))
                    })?;
                let count: i64 = row.and_then(|r| r.try_get("", "cnt").ok()).unwrap_or(0);
                if count == 0 {
                    let sql = format!(
                        "ALTER TABLE {sync_state} ADD COLUMN authority_id VARCHAR(64) NULL"
                    );
                    if let Err(err) = self
                        .db
                        .execute_raw(Statement::from_string(backend, sql))
                        .await
                    {
                        let msg = err.to_string();
                        if !msg.contains("Duplicate column name") && !msg.contains("1060") {
                            return Err(AuthzError::Unavailable(format!(
                                "failed to add authority_id column on {sync_state}: {err}"
                            )));
                        }
                    }
                }
            }
            DbBackend::Postgres | _ => {
                let sql = format!(
                    "ALTER TABLE {sync_state} ADD COLUMN IF NOT EXISTS authority_id VARCHAR(64) NULL"
                );
                self.db
                    .execute_raw(Statement::from_string(backend, sql))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!(
                            "failed to add authority_id column on {sync_state}: {err}"
                        ))
                    })?;
            }
        }
        Ok(())
    }

    pub(super) async fn authority_id_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<String, AuthzError> {
        let sync_state = self.tables.sync_state_table();
        let p1 = Self::placeholder(backend, 1);
        let sel_sql = format!("SELECT authority_id FROM {sync_state} WHERE state_key = {p1}");
        if let Some(existing) = self.query_authority_id_row(conn, backend, &sel_sql).await? {
            return Ok(existing);
        }

        let candidate = generate_authority_id()?;
        let now = now_utc_us();
        let p2 = Self::placeholder(backend, 2);
        let p3 = Self::placeholder(backend, 3);
        let ins_sql = match backend {
            DbBackend::MySql => format!(
                "INSERT IGNORE INTO {sync_state} (state_key, authoritative_revision, authority_id, updated_at) \
                 VALUES ({p1}, 0, {p2}, {p3})"
            ),
            _ => format!(
                "INSERT INTO {sync_state} (state_key, authoritative_revision, authority_id, updated_at) \
                 VALUES ({p1}, 0, {p2}, {p3}) ON CONFLICT (state_key) DO NOTHING"
            ),
        };
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            ins_sql,
            vec![
                SeaValue::from(AUTHZ_SELF_AUTHORITY_KEY.to_owned()),
                SeaValue::from(Some(candidate.clone())),
                SeaValue::from(now),
            ],
        ))
        .await
        .map_err(|err| AuthzError::Unavailable(format!("persist authority_id failed: {err}")))?;

        if let Some(persisted) = self.query_authority_id_row(conn, backend, &sel_sql).await? {
            return Ok(persisted);
        }

        let upd_sql = format!(
            "UPDATE {sync_state} SET authority_id = {p1}, updated_at = {p2} \
             WHERE state_key = {p3} AND authority_id IS NULL"
        );
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            upd_sql,
            vec![
                SeaValue::from(Some(candidate)),
                SeaValue::from(now),
                SeaValue::from(AUTHZ_SELF_AUTHORITY_KEY.to_owned()),
            ],
        ))
        .await
        .map_err(|err| AuthzError::Unavailable(format!("backfill authority_id failed: {err}")))?;

        self.query_authority_id_row(conn, backend, &sel_sql)
            .await?
            .ok_or_else(|| {
                AuthzError::Unavailable(
                    "persisted authority_id row missing after insert".to_owned(),
                )
            })
    }

    async fn query_authority_id_row<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
        sel_sql: &str,
    ) -> Result<Option<String>, AuthzError> {
        let row = conn
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                sel_sql.to_owned(),
                vec![SeaValue::from(AUTHZ_SELF_AUTHORITY_KEY.to_owned())],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("query authority_id failed: {err}")))?;
        let raw: Option<String> = row.and_then(|r| r.try_get("", "authority_id").ok().flatten());
        Ok(normalize_authority_id(raw.as_deref()).map(str::to_owned))
    }

    pub(super) async fn authoritative_state_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<(Option<String>, u64), AuthzError> {
        let sync_state = self.tables.sync_state_table();
        let p1 = Self::placeholder(backend, 1);
        let sql = format!(
            "SELECT authoritative_revision AS rev, authority_id FROM {sync_state} WHERE state_key = {p1}"
        );
        let row = conn
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![SeaValue::from(AUTHZ_SYNC_STATE_KEY.to_owned())],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("query authoritative_state failed: {err}"))
            })?;
        let Some(row) = row else {
            return Ok((None, 0));
        };
        let rev: i64 = row.try_get("", "rev").unwrap_or(0);
        let raw_auth: Option<String> = row.try_get("", "authority_id").ok().flatten();
        let auth = normalize_authority_id(raw_auth.as_deref()).map(str::to_owned);
        Ok((auth, rev.max(0) as u64))
    }

    pub(super) async fn authoritative_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<u64, AuthzError> {
        Ok(self.authoritative_state_on(conn, backend).await?.1)
    }

    pub(super) async fn set_authoritative_state_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
        authority_id: Option<&str>,
        revision: u64,
        now_us: i64,
    ) -> Result<(), AuthzError> {
        let sync_state = self.tables.sync_state_table();
        let p1 = Self::placeholder(backend, 1);
        let del_sql = format!("DELETE FROM {sync_state} WHERE state_key = {p1}");
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            del_sql,
            vec![SeaValue::from(AUTHZ_SYNC_STATE_KEY.to_owned())],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("delete authoritative_state failed: {err}"))
        })?;
        let p2 = Self::placeholder(backend, 2);
        let p3 = Self::placeholder(backend, 3);
        let p4 = Self::placeholder(backend, 4);
        let ins_sql = format!(
            "INSERT INTO {sync_state} (state_key, authoritative_revision, authority_id, updated_at) \
             VALUES ({p1}, {p2}, {p3}, {p4})"
        );
        let normalized_auth = normalize_authority_id(authority_id).map(str::to_owned);
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            ins_sql,
            vec![
                SeaValue::from(AUTHZ_SYNC_STATE_KEY.to_owned()),
                SeaValue::from(revision as i64),
                SeaValue::from(normalized_auth),
                SeaValue::from(now_us),
            ],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("upsert authoritative_state failed: {err}"))
        })?;
        Ok(())
    }
}
