use super::SqlEntityStore;
use crate::auth::engine::store::{now_utc_us, StoredManifest};
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{
    ConnectionTrait, DbBackend, QueryResult, Statement, TransactionTrait, Value as SeaValue,
};

impl SqlEntityStore {
    pub(crate) fn manifests_table_ddl(backend: DbBackend, table: &str) -> String {
        let json_col = if backend == DbBackend::MySql {
            "MEDIUMTEXT"
        } else {
            "TEXT"
        };
        format!(
            r#"CREATE TABLE IF NOT EXISTS {table} (
                    app_slug VARCHAR(128) NOT NULL PRIMARY KEY,
                    build_version VARCHAR(128) NOT NULL,
                    digest VARCHAR(128) NOT NULL,
                    manifest_json {json_col} NOT NULL,
                    revision BIGINT NOT NULL DEFAULT 0,
                    updated_at BIGINT NOT NULL
                )"#
        )
    }

    fn parse_manifest_row(row: &QueryResult) -> Result<StoredManifest, AuthzError> {
        let app_slug: String = row.try_get("", "app_slug").map_err(|err| {
            AuthzError::Unavailable(format!("decode auth_manifests.app_slug failed: {err}"))
        })?;
        let build_version: String = row.try_get("", "build_version").unwrap_or_default();
        let digest: String = row.try_get("", "digest").unwrap_or_default();
        let manifest_json: String = row.try_get("", "manifest_json").map_err(|err| {
            AuthzError::Unavailable(format!("decode auth_manifests.manifest_json failed: {err}"))
        })?;
        let revision: i64 = row.try_get("", "revision").unwrap_or(0);
        let updated_at: i64 = row.try_get("", "updated_at").unwrap_or(0);
        Ok(StoredManifest {
            app_slug,
            build_version,
            digest,
            manifest_json,
            revision: revision.max(0) as u64,
            updated_at,
        })
    }

    pub(super) async fn put_manifest_impl(
        &self,
        mut manifest: StoredManifest,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() {
            return Err(AuthzError::Internal(
                "authorization change requires a non-empty reason".to_owned(),
            ));
        }
        if manifest.app_slug.trim().is_empty() {
            return Err(AuthzError::Internal(
                "manifest app_slug must not be empty".to_owned(),
            ));
        }
        let backend = self.db.get_database_backend();
        let now = if manifest.updated_at > 0 {
            manifest.updated_at
        } else {
            now_utc_us()
        };
        manifest.updated_at = now;
        let table = self.tables.manifests_table();

        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin put_manifest tx failed: {err}"))
        })?;
        let rev = self.current_revision_on(&tx, backend).await? + 1;
        manifest.revision = rev;

        let del_sql = format!(
            "DELETE FROM {table} WHERE app_slug = {}",
            Self::placeholder(backend, 1)
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            del_sql,
            vec![SeaValue::from(manifest.app_slug.clone())],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("put manifest delete step failed: {err}"))
        })?;

        let phs: Vec<String> = (1..=6).map(|i| Self::placeholder(backend, i)).collect();
        let ins_sql = format!(
            "INSERT INTO {table} (app_slug, build_version, digest, manifest_json, revision, updated_at) VALUES ({})",
            phs.join(", ")
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            ins_sql,
            vec![
                SeaValue::from(manifest.app_slug.clone()),
                SeaValue::from(manifest.build_version.clone()),
                SeaValue::from(manifest.digest.clone()),
                SeaValue::from(manifest.manifest_json.clone()),
                SeaValue::from(rev as i64),
                SeaValue::from(now),
            ],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("put manifest insert step failed: {err}"))
        })?;

        let change_event = EntityUid::new("AppAuthzManifest", manifest.app_slug.clone())
            .ok()
            .and_then(|target| {
                AuthzChangeEvent::new(AuthzChangeKind::EntityUpdated, actor, target, reason)
                    .ok()
                    .map(|event| {
                        event.with_after(serde_json::json!({
                            "app_slug": manifest.app_slug,
                            "build_version": manifest.build_version,
                            "digest": manifest.digest,
                        }))
                    })
            });
        if let Some(ref event) = change_event {
            self.record_change_on_conn(&tx, event).await?;
        }

        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit put_manifest tx failed: {err}"))
        })?;

        if self.audit_tables.is_none() {
            if let Some(event) = change_event {
                self.audit.record_change(event);
            }
        }
        Ok(rev)
    }

    pub(super) async fn get_manifest_impl(
        &self,
        app_slug: &str,
    ) -> Result<Option<StoredManifest>, AuthzError> {
        let backend = self.db.get_database_backend();
        let table = self.tables.manifests_table();
        let sql = format!(
            "SELECT app_slug, build_version, digest, manifest_json, revision, updated_at \
             FROM {table} WHERE app_slug = {}",
            Self::placeholder(backend, 1)
        );
        let row = self
            .db
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![SeaValue::from(app_slug.to_owned())],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("get manifest failed: {err}")))?;
        row.as_ref().map(Self::parse_manifest_row).transpose()
    }

    pub(super) async fn list_manifests_impl(&self) -> Result<Vec<StoredManifest>, AuthzError> {
        let backend = self.db.get_database_backend();
        let table = self.tables.manifests_table();
        let sql = format!(
            "SELECT app_slug, build_version, digest, manifest_json, revision, updated_at \
             FROM {table} ORDER BY app_slug ASC"
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_string(backend, sql))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("list manifests failed: {err}")))?;
        rows.iter().map(Self::parse_manifest_row).collect()
    }
}
