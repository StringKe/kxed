use super::SqlEntityStore;
use crate::auth::engine::store::now_utc_us;
use kxed_core::auth::AuthzError;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value as SeaValue};

/// 本库版本号计数行，与镜像水位 `hub` 分开：本地写入不能推进已应用的权威水位。
const AUTHZ_LOCAL_REVISION_KEY: &str = "revision";

impl SqlEntityStore {
    /// 在写事务内分配下一个版本号。计数行的行锁持有到事务结束，写事务因此按版本号顺序提交。
    pub(super) async fn next_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
    ) -> Result<u64, AuthzError> {
        self.reserve_revision_on(conn, backend, 0).await
    }

    /// 同 [`Self::next_revision_on`]，且计数不低于 `at_least`，供直接写入外来版本号的增量同步使用。
    pub(super) async fn reserve_revision_on<C: ConnectionTrait>(
        &self,
        conn: &C,
        backend: DbBackend,
        at_least: u64,
    ) -> Result<u64, AuthzError> {
        let sync_state = self.tables.sync_state_table();
        let p1 = Self::placeholder(backend, 1);
        let p2 = Self::placeholder(backend, 2);
        // 必须真的改动该行：快照隔离下只有本事务写过的行才读得到最新值，只加锁会读回旧计数。
        let bump_sql = match backend {
            DbBackend::MySql => format!(
                "INSERT INTO {sync_state} (state_key, authoritative_revision, updated_at) VALUES ({p1}, 1, {p2}) \
                 ON DUPLICATE KEY UPDATE authoritative_revision = authoritative_revision + 1, updated_at = VALUES(updated_at)"
            ),
            _ => format!(
                "INSERT INTO {sync_state} (state_key, authoritative_revision, updated_at) VALUES ({p1}, 1, {p2}) \
                 ON CONFLICT (state_key) DO UPDATE SET \
                 authoritative_revision = {sync_state}.authoritative_revision + 1, updated_at = excluded.updated_at"
            ),
        };
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            bump_sql,
            vec![
                SeaValue::from(AUTHZ_LOCAL_REVISION_KEY.to_owned()),
                SeaValue::from(now_utc_us()),
            ],
        ))
        .await
        .map_err(|err| AuthzError::Unavailable(format!("bump revision failed: {err}")))?;

        let row = conn
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                format!(
                    "SELECT authoritative_revision AS rev FROM {sync_state} WHERE state_key = {p1}"
                ),
                vec![SeaValue::from(AUTHZ_LOCAL_REVISION_KEY.to_owned())],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("read revision failed: {err}")))?
            .ok_or_else(|| AuthzError::Unavailable("revision row missing after bump".to_owned()))?;
        let counted: i64 = row
            .try_get("", "rev")
            .map_err(|err| AuthzError::Unavailable(format!("decode revision failed: {err}")))?;
        let counted = counted.max(0) as u64;

        // 存量库没有计数行，应用自写的行也不经过计数，用表内最大值兜底。
        let floor = (self.current_revision_on(conn, backend).await? + 1).max(at_least);
        if counted >= floor {
            return Ok(counted);
        }
        conn.execute_raw(Statement::from_sql_and_values(
            backend,
            format!("UPDATE {sync_state} SET authoritative_revision = {p1} WHERE state_key = {p2}"),
            vec![
                SeaValue::from(floor as i64),
                SeaValue::from(AUTHZ_LOCAL_REVISION_KEY.to_owned()),
            ],
        ))
        .await
        .map_err(|err| AuthzError::Unavailable(format!("raise revision failed: {err}")))?;
        Ok(floor)
    }
}
