use super::SqlEntityStore;
use super::comments::POLICY_TEMPLATES_REVISION_INDEX_COMMENT;
use crate::auth::engine::store::{StoredPolicyTemplate, now_utc_us};
use crate::seaorm::sql::comments::escape as escape_comment;
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{
    ConnectionTrait, DbBackend, QueryResult, Statement, TransactionTrait, Value as SeaValue,
};

impl SqlEntityStore {
    pub(crate) fn policy_templates_table_ddl(
        backend: DbBackend,
        table: &str,
        rev_idx: &str,
    ) -> String {
        let inline_idx = if backend == DbBackend::MySql {
            format!(
                ",\n                    INDEX {rev_idx} (revision) COMMENT '{}'",
                escape_comment(POLICY_TEMPLATES_REVISION_INDEX_COMMENT),
            )
        } else {
            String::new()
        };
        format!(
            r#"CREATE TABLE IF NOT EXISTS {table} (
                    template_id VARCHAR(191) NOT NULL PRIMARY KEY,
                    app_slug VARCHAR(128) NULL,
                    source TEXT NOT NULL,
                    revision BIGINT NOT NULL,
                    enabled BOOLEAN NOT NULL DEFAULT TRUE,
                    created_at BIGINT NOT NULL,
                    created_by_id VARCHAR(256) NULL,
                    created_by_type VARCHAR(64) NULL,
                    updated_at BIGINT NOT NULL,
                    updated_by_id VARCHAR(256) NULL,
                    updated_by_type VARCHAR(64) NULL,
                    deleted_at BIGINT NULL,
                    deleted_by_id VARCHAR(256) NULL,
                    deleted_by_type VARCHAR(64) NULL{inline_idx}
                )"#
        )
    }

    pub(super) fn parse_policy_template_row(
        row: &QueryResult,
    ) -> Result<StoredPolicyTemplate, AuthzError> {
        let id: String = row.try_get("", "template_id").map_err(|err| {
            AuthzError::Unavailable(format!(
                "decode auth_policy_templates.template_id failed: {err}"
            ))
        })?;
        let app_slug: Option<String> = row.try_get("", "app_slug").ok().flatten();
        let source: String = row.try_get("", "source").map_err(|err| {
            AuthzError::Unavailable(format!("decode auth_policy_templates.source failed: {err}"))
        })?;
        let revision: i64 = row.try_get("", "revision").unwrap_or(0);
        let enabled: bool = row.try_get("", "enabled").unwrap_or(true);
        Ok(StoredPolicyTemplate {
            id,
            app_slug,
            source,
            revision: revision.max(0) as u64,
            enabled,
        })
    }

    pub(super) async fn list_policy_templates_impl(
        &self,
    ) -> Result<Vec<StoredPolicyTemplate>, AuthzError> {
        let backend = self.db.get_database_backend();
        let table = self.tables.policy_templates_table();
        let sql = format!(
            "SELECT template_id, app_slug, source, revision, enabled \
             FROM {table} WHERE deleted_at IS NULL AND enabled = TRUE ORDER BY template_id ASC"
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_string(backend, sql))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("list policy templates failed: {err}"))
            })?;
        rows.iter().map(Self::parse_policy_template_row).collect()
    }

    pub(super) async fn put_policy_template_impl(
        &self,
        template: StoredPolicyTemplate,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || template.id.trim().is_empty() {
            return Err(AuthzError::Internal(
                "policy template id and reason must not be empty".to_owned(),
            ));
        }
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);
        let table = self.tables.policy_templates_table();

        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin put_policy_template tx failed: {err}"))
        })?;
        let rev = self.current_revision_on(&tx, backend).await? + 1;

        let del_sql = format!(
            "DELETE FROM {table} WHERE template_id = {}",
            Self::placeholder(backend, 1)
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            del_sql,
            vec![SeaValue::from(template.id.clone())],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("put policy template delete step failed: {err}"))
        })?;

        let phs: Vec<String> = (1..=11).map(|i| Self::placeholder(backend, i)).collect();
        let ins_sql = format!(
            "INSERT INTO {table} (template_id, app_slug, source, revision, enabled, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
            phs.join(", ")
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            ins_sql,
            vec![
                SeaValue::from(template.id.clone()),
                SeaValue::from(template.app_slug.clone()),
                SeaValue::from(template.source.clone()),
                SeaValue::from(rev as i64),
                SeaValue::from(template.enabled),
                SeaValue::from(now),
                SeaValue::from(actor_id.clone()),
                SeaValue::from(Some(actor_ty.clone())),
                SeaValue::from(now),
                SeaValue::from(actor_id),
                SeaValue::from(Some(actor_ty)),
            ],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("put policy template insert step failed: {err}"))
        })?;

        let change_event = EntityUid::new("PolicyTemplate", template.id.clone())
            .ok()
            .and_then(|target| {
                AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason).ok()
            });
        if let Some(ref event) = change_event {
            self.record_change_on_conn(&tx, event).await?;
        }
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit put_policy_template tx failed: {err}"))
        })?;
        if self.audit_tables.is_none() {
            if let Some(event) = change_event {
                self.audit.record_change(event);
            }
        }
        Ok(rev)
    }

    pub(super) async fn delete_policy_template_impl(
        &self,
        template_id: &str,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || template_id.trim().is_empty() {
            return Err(AuthzError::Internal(
                "policy template id and reason must not be empty".to_owned(),
            ));
        }
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);
        let tpl_table = self.tables.policy_templates_table();
        let links_table = self.tables.template_links_table();

        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin delete_policy_template tx failed: {err}"))
        })?;
        let rev = self.current_revision_on(&tx, backend).await? + 1;

        for (table, label) in [
            (&tpl_table, "delete policy template"),
            (&links_table, "cascade delete template links"),
        ] {
            let sql = format!(
                "UPDATE {table} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
                 WHERE template_id = {} AND deleted_at IS NULL",
                Self::placeholder(backend, 1),
                Self::placeholder(backend, 2),
                Self::placeholder(backend, 3),
                Self::placeholder(backend, 4),
                Self::placeholder(backend, 5),
                Self::placeholder(backend, 6),
            );
            tx.execute_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![
                    SeaValue::from(now),
                    SeaValue::from(actor_id.clone()),
                    SeaValue::from(Some(actor_ty.clone())),
                    SeaValue::from(now),
                    SeaValue::from(rev as i64),
                    SeaValue::from(template_id.to_owned()),
                ],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("{label} failed: {err}")))?;
        }

        let change_event = EntityUid::new("PolicyTemplate", template_id)
            .ok()
            .and_then(|target| {
                AuthzChangeEvent::new(AuthzChangeKind::PolicyPublished, actor, target, reason).ok()
            });
        if let Some(ref event) = change_event {
            self.record_change_on_conn(&tx, event).await?;
        }
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit delete_policy_template tx failed: {err}"))
        })?;
        if self.audit_tables.is_none() {
            if let Some(event) = change_event {
                self.audit.record_change(event);
            }
        }
        Ok(rev)
    }
}
