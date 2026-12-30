use super::SqlEntityStore;
use super::comments::{
    TEMPLATE_LINKS_REVISION_INDEX_COMMENT, TEMPLATE_LINKS_TEMPLATE_INDEX_COMMENT,
};
use crate::auth::engine::store::{StoredTemplateLink, now_utc_us, validate_template_link_mutation};
use crate::seaorm::sql::comments::escape as escape_comment;
use kxed_core::audit::{Actor, AuthzChangeEvent, AuthzChangeKind};
use kxed_core::auth::{AuthzError, EntityUid};
use sea_orm::{
    ConnectionTrait, DbBackend, QueryResult, Statement, TransactionTrait, Value as SeaValue,
};

impl SqlEntityStore {
    pub(crate) fn template_links_table_ddl(
        backend: DbBackend,
        table: &str,
        rev_idx: &str,
        tpl_idx: &str,
    ) -> String {
        let inline_idx = if backend == DbBackend::MySql {
            format!(
                ",\n                    INDEX {rev_idx} (revision) COMMENT '{}',\n                    INDEX {tpl_idx} (template_id, deleted_at) COMMENT '{}'",
                escape_comment(TEMPLATE_LINKS_REVISION_INDEX_COMMENT),
                escape_comment(TEMPLATE_LINKS_TEMPLATE_INDEX_COMMENT),
            )
        } else {
            String::new()
        };
        format!(
            r#"CREATE TABLE IF NOT EXISTS {table} (
                    link_id VARCHAR(191) NOT NULL PRIMARY KEY,
                    template_id VARCHAR(191) NOT NULL,
                    principal_type VARCHAR(128) NULL,
                    principal_id VARCHAR(256) NULL,
                    resource_type VARCHAR(128) NULL,
                    resource_id VARCHAR(256) NULL,
                    expires_at_us BIGINT NULL,
                    granted_by_type VARCHAR(64) NOT NULL,
                    granted_by_id VARCHAR(256) NOT NULL,
                    reason TEXT NOT NULL,
                    revision BIGINT NOT NULL DEFAULT 0,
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

    pub(super) fn parse_template_link_row(
        row: &QueryResult,
    ) -> Result<StoredTemplateLink, AuthzError> {
        let link_id: String = row.try_get("", "link_id").map_err(|err| {
            AuthzError::Unavailable(format!("decode auth_template_links.link_id failed: {err}"))
        })?;
        let template_id: String = row.try_get("", "template_id").map_err(|err| {
            AuthzError::Unavailable(format!(
                "decode auth_template_links.template_id failed: {err}"
            ))
        })?;
        let p_ty: Option<String> = row.try_get("", "principal_type").ok().flatten();
        let p_id: Option<String> = row.try_get("", "principal_id").ok().flatten();
        let principal = match (p_ty, p_id) {
            (Some(ty), Some(id)) => Some(EntityUid::new(ty, id)?),
            _ => None,
        };
        let r_ty: Option<String> = row.try_get("", "resource_type").ok().flatten();
        let r_id: Option<String> = row.try_get("", "resource_id").ok().flatten();
        let resource = match (r_ty, r_id) {
            (Some(ty), Some(id)) => Some(EntityUid::new(ty, id)?),
            _ => None,
        };
        let expires_at_us: Option<i64> = row.try_get("", "expires_at_us").ok().flatten();
        let granted_by_type: String = row.try_get("", "granted_by_type").unwrap_or_default();
        let granted_by_id: String = row.try_get("", "granted_by_id").unwrap_or_default();
        let reason: String = row.try_get("", "reason").unwrap_or_default();
        Ok(StoredTemplateLink {
            link_id,
            template_id,
            principal,
            resource,
            expires_at_us,
            granted_by_type,
            granted_by_id,
            reason,
        })
    }

    pub(super) async fn list_template_links_impl(
        &self,
        now_us: i64,
    ) -> Result<Vec<StoredTemplateLink>, AuthzError> {
        let backend = self.db.get_database_backend();
        let table = self.tables.template_links_table();
        let sql = format!(
            "SELECT link_id, template_id, principal_type, principal_id, resource_type, resource_id, \
                    expires_at_us, granted_by_type, granted_by_id, reason \
             FROM {table} \
             WHERE deleted_at IS NULL AND (expires_at_us IS NULL OR expires_at_us > {}) \
             ORDER BY link_id ASC",
            Self::placeholder(backend, 1)
        );
        let rows = self
            .db
            .query_all_raw(Statement::from_sql_and_values(
                backend,
                sql,
                vec![SeaValue::from(now_us)],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("list template links failed: {err}")))?;
        rows.iter().map(Self::parse_template_link_row).collect()
    }

    pub(super) async fn link_template_impl(
        &self,
        link: StoredTemplateLink,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        validate_template_link_mutation(&link, actor, reason)?;
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);
        let table = self.tables.template_links_table();

        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin link_template tx failed: {err}"))
        })?;
        let rev = self.next_revision_on(&tx, backend).await?;

        let del_sql = format!(
            "DELETE FROM {table} WHERE link_id = {}",
            Self::placeholder(backend, 1)
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            del_sql,
            vec![SeaValue::from(link.link_id.clone())],
        ))
        .await
        .map_err(|err| {
            AuthzError::Unavailable(format!("link template delete step failed: {err}"))
        })?;

        let phs: Vec<String> = (1..=17).map(|i| Self::placeholder(backend, i)).collect();
        let ins_sql = format!(
            "INSERT INTO {table} (link_id, template_id, principal_type, principal_id, resource_type, resource_id, expires_at_us, granted_by_type, granted_by_id, reason, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES ({})",
            phs.join(", ")
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            ins_sql,
            vec![
                SeaValue::from(link.link_id.clone()),
                SeaValue::from(link.template_id.clone()),
                SeaValue::from(link.principal.as_ref().map(|u| u.entity_type().to_owned())),
                SeaValue::from(link.principal.as_ref().map(|u| u.id().to_owned())),
                SeaValue::from(link.resource.as_ref().map(|u| u.entity_type().to_owned())),
                SeaValue::from(link.resource.as_ref().map(|u| u.id().to_owned())),
                SeaValue::from(link.expires_at_us),
                SeaValue::from(link.granted_by_type.clone()),
                SeaValue::from(link.granted_by_id.clone()),
                SeaValue::from(link.reason.clone()),
                SeaValue::from(rev as i64),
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
            AuthzError::Unavailable(format!("link template insert step failed: {err}"))
        })?;

        let target = link
            .principal
            .clone()
            .or_else(|| link.resource.clone())
            .or_else(|| EntityUid::new("TemplateLink", link.link_id.clone()).ok());
        let change_event = target.and_then(|uid| {
            AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, actor, uid, reason)
                .ok()
                .map(|mut ev| {
                    if let Ok(val) = serde_json::to_value(&link) {
                        ev = ev.with_after(val);
                    }
                    ev
                })
        });
        if let Some(ref event) = change_event {
            self.record_change_on_conn(&tx, event).await?;
        }
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit link_template tx failed: {err}"))
        })?;
        if self.audit_tables.is_none()
            && let Some(event) = change_event
        {
            self.audit.record_change(event);
        }
        Ok(rev)
    }

    pub(super) async fn unlink_template_impl(
        &self,
        link_id: &str,
        actor: &Actor,
        reason: &str,
    ) -> Result<u64, AuthzError> {
        if reason.trim().is_empty() || link_id.trim().is_empty() {
            return Err(AuthzError::Internal(
                "template link id and reason must not be empty".to_owned(),
            ));
        }
        let backend = self.db.get_database_backend();
        let now = now_utc_us();
        let actor_ty = actor.entity_type().to_owned();
        let actor_id = actor.entity_id().map(str::to_owned);
        let table = self.tables.template_links_table();

        let tx = self.db.begin().await.map_err(|err| {
            AuthzError::Unavailable(format!("begin unlink_template tx failed: {err}"))
        })?;
        // 先取号再读：SQLite 的先读后写事务升级写锁时直接 BUSY，不排队。
        let rev = self.next_revision_on(&tx, backend).await?;
        let sel_sql = format!(
            "SELECT principal_type, principal_id FROM {table} WHERE link_id = {} AND deleted_at IS NULL",
            Self::placeholder(backend, 1)
        );
        let mut target_uid: Option<EntityUid> = None;
        if let Some(row) = tx
            .query_one_raw(Statement::from_sql_and_values(
                backend,
                sel_sql,
                vec![SeaValue::from(link_id.to_owned())],
            ))
            .await
            .map_err(|err| AuthzError::Unavailable(format!("unlink lookup failed: {err}")))?
        {
            let p_ty: Option<String> = row.try_get("", "principal_type").ok().flatten();
            let p_id: Option<String> = row.try_get("", "principal_id").ok().flatten();
            if let (Some(ty), Some(id)) = (p_ty, p_id) {
                if let Some(a_id) = actor.entity_id()
                    && actor.entity_type() == ty
                    && a_id == id
                {
                    return Err(AuthzError::Forbidden {
                        reason: "auth.self_role_mutation_forbidden".to_owned(),
                        decision: None,
                    });
                }
                target_uid = EntityUid::new(ty, id).ok();
            }
        }

        let upd_sql = format!(
            "UPDATE {table} SET deleted_at = {}, deleted_by_id = {}, deleted_by_type = {}, updated_at = {}, revision = {} \
             WHERE link_id = {} AND deleted_at IS NULL",
            Self::placeholder(backend, 1),
            Self::placeholder(backend, 2),
            Self::placeholder(backend, 3),
            Self::placeholder(backend, 4),
            Self::placeholder(backend, 5),
            Self::placeholder(backend, 6),
        );
        tx.execute_raw(Statement::from_sql_and_values(
            backend,
            upd_sql,
            vec![
                SeaValue::from(now),
                SeaValue::from(actor_id),
                SeaValue::from(Some(actor_ty)),
                SeaValue::from(now),
                SeaValue::from(rev as i64),
                SeaValue::from(link_id.to_owned()),
            ],
        ))
        .await
        .map_err(|err| AuthzError::Unavailable(format!("unlink template failed: {err}")))?;

        let target = target_uid.or_else(|| EntityUid::new("TemplateLink", link_id).ok());
        let change_event = target.and_then(|uid| {
            AuthzChangeEvent::new(AuthzChangeKind::EdgeRevoked, actor, uid, reason).ok()
        });
        if let Some(ref event) = change_event {
            self.record_change_on_conn(&tx, event).await?;
        }
        tx.commit().await.map_err(|err| {
            AuthzError::Unavailable(format!("commit unlink_template tx failed: {err}"))
        })?;
        if self.audit_tables.is_none()
            && let Some(event) = change_event
        {
            self.audit.record_change(event);
        }
        Ok(rev)
    }
}
