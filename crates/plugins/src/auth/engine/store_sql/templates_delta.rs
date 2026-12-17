use super::delta_sql::{
    dedup_last, next_ph, row_placeholders, soft_delete_header, DELTA_DELETE_CHUNK,
    DELTA_EDGE_CHUNK, DELTA_POLICY_CHUNK,
};
use super::SqlEntityStore;
use crate::auth::engine::store::{StoreDelta, StoredPolicyTemplate, StoredTemplateLink};
use kxed_core::auth::AuthzError;
use sea_orm::{ConnectionTrait, DbBackend, Statement, Value as SeaValue};

fn build_id_conds(
    backend: DbBackend,
    col: &str,
    ids: &[&str],
    idx: &mut usize,
    vals: &mut Vec<SeaValue>,
) -> String {
    let mut phs = Vec::with_capacity(ids.len());
    for id in ids {
        phs.push(next_ph(backend, idx));
        vals.push(SeaValue::from((*id).to_owned()));
    }
    format!("{col} IN ({})", phs.join(", "))
}

impl SqlEntityStore {
    pub(super) async fn export_templates_and_links_delta(
        &self,
        since_revision: u64,
        now_us: i64,
    ) -> Result<
        (
            Vec<StoredPolicyTemplate>,
            Vec<StoredTemplateLink>,
            Vec<String>,
            Vec<String>,
        ),
        AuthzError,
    > {
        let backend = self.db.get_database_backend();
        let tpl_table = self.tables.policy_templates_table();
        let links_table = self.tables.template_links_table();
        let p1 = Self::placeholder(backend, 1);
        let p2 = Self::placeholder(backend, 2);

        let tpl_sql = format!(
            "SELECT template_id, app_slug, source, revision, enabled, deleted_at \
             FROM {tpl_table} WHERE revision > {p1} ORDER BY template_id ASC"
        );
        let tpl_rows = self
            .db
            .query_all_raw(Statement::from_sql_and_values(
                backend,
                tpl_sql,
                vec![SeaValue::from(since_revision as i64)],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("export delta policy templates failed: {err}"))
            })?;
        let mut policy_templates = Vec::new();
        let mut deleted_policy_templates = Vec::new();
        for row in &tpl_rows {
            let deleted_at: Option<i64> = row.try_get("", "deleted_at").ok().flatten();
            let tpl = Self::parse_policy_template_row(row)?;
            if deleted_at.is_some() || !tpl.enabled {
                deleted_policy_templates.push(tpl.id);
            } else {
                policy_templates.push(tpl);
            }
        }

        let link_sql = format!(
            "SELECT link_id, template_id, principal_type, principal_id, resource_type, resource_id, \
                    expires_at_us, granted_by_type, granted_by_id, reason, deleted_at \
             FROM {links_table} \
             WHERE revision > {p1} AND (deleted_at IS NOT NULL OR expires_at_us IS NULL OR expires_at_us > {p2}) \
             ORDER BY link_id ASC"
        );
        let link_rows = self
            .db
            .query_all_raw(Statement::from_sql_and_values(
                backend,
                link_sql,
                vec![
                    SeaValue::from(since_revision as i64),
                    SeaValue::from(now_us),
                ],
            ))
            .await
            .map_err(|err| {
                AuthzError::Unavailable(format!("export delta template links failed: {err}"))
            })?;
        let mut template_links = Vec::new();
        let mut deleted_template_links = Vec::new();
        for row in &link_rows {
            let deleted_at: Option<i64> = row.try_get("", "deleted_at").ok().flatten();
            if deleted_at.is_some() {
                let link_id: String = row.try_get("", "link_id").unwrap_or_default();
                deleted_template_links.push(link_id);
            } else {
                template_links.push(Self::parse_template_link_row(row)?);
            }
        }

        Ok((
            policy_templates,
            template_links,
            deleted_policy_templates,
            deleted_template_links,
        ))
    }

    pub(super) async fn apply_template_soft_deletes<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        delta: &StoreDelta,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let tpl_table = self.tables.policy_templates_table();
        let links_table = self.tables.template_links_table();

        let del_tpls: Vec<&str> = delta
            .deleted_policy_templates
            .iter()
            .map(String::as_str)
            .collect();
        for chunk in del_tpls.chunks(DELTA_DELETE_CHUNK) {
            for (table, extra_where, label) in [
                (&tpl_table, "", "delete policy template"),
                (
                    &links_table,
                    "deleted_at IS NULL AND ",
                    "cascade delete template links",
                ),
            ] {
                let mut idx = 1;
                let (set_clause, mut vals) = soft_delete_header(backend, now, rev, &mut idx);
                let cond = build_id_conds(backend, "template_id", chunk, &mut idx, &mut vals);
                let sql = format!("UPDATE {table} {set_clause} WHERE {extra_where}{cond}");
                tx.execute_raw(Statement::from_sql_and_values(backend, sql, vals))
                    .await
                    .map_err(|err| {
                        AuthzError::Unavailable(format!("apply_delta {label} failed: {err}"))
                    })?;
            }
        }

        let del_links: Vec<&str> = delta
            .deleted_template_links
            .iter()
            .map(String::as_str)
            .collect();
        for chunk in del_links.chunks(DELTA_DELETE_CHUNK) {
            let mut idx = 1;
            let (set_clause, mut vals) = soft_delete_header(backend, now, rev, &mut idx);
            let cond = build_id_conds(backend, "link_id", chunk, &mut idx, &mut vals);
            let sql = format!("UPDATE {links_table} {set_clause} WHERE {cond}");
            tx.execute_raw(Statement::from_sql_and_values(backend, sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!(
                        "apply_delta delete template link failed: {err}"
                    ))
                })?;
        }
        Ok(())
    }

    pub(super) async fn apply_policy_templates_batch<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        templates: &[StoredPolicyTemplate],
        is_full: bool,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let table = self.tables.policy_templates_table();
        let deduped = dedup_last(templates, |t| t.id.as_str());
        for chunk in deduped.chunks(DELTA_POLICY_CHUNK) {
            if !is_full {
                let ids: Vec<&str> = chunk.iter().map(|t| t.id.as_str()).collect();
                let mut idx = 1;
                let mut vals = Vec::with_capacity(ids.len());
                let cond = build_id_conds(backend, "template_id", &ids, &mut idx, &mut vals);
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    format!("DELETE FROM {table} WHERE {cond}"),
                    vals,
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!(
                        "apply_delta del policy template failed: {err}"
                    ))
                })?;
            }
            let mut idx = 1;
            let mut row_phs = Vec::with_capacity(chunk.len());
            let mut vals = Vec::with_capacity(chunk.len() * 11);
            for tpl in chunk {
                row_phs.push(row_placeholders(backend, 11, &mut idx));
                vals.extend([
                    SeaValue::from(tpl.id.clone()),
                    SeaValue::from(tpl.app_slug.clone()),
                    SeaValue::from(tpl.source.clone()),
                    SeaValue::from(rev),
                    SeaValue::from(tpl.enabled),
                    SeaValue::from(now),
                    SeaValue::from(Some("sync".to_owned())),
                    SeaValue::from(Some("system".to_owned())),
                    SeaValue::from(now),
                    SeaValue::from(Some("sync".to_owned())),
                    SeaValue::from(Some("system".to_owned())),
                ]);
            }
            let ins_sql = format!(
                "INSERT INTO {table} (template_id, app_slug, source, revision, enabled, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES {}",
                row_phs.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(backend, ins_sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!(
                        "apply_delta ins policy template failed: {err}"
                    ))
                })?;
        }
        Ok(())
    }

    pub(super) async fn apply_template_links_batch<C: ConnectionTrait>(
        &self,
        tx: &C,
        backend: DbBackend,
        links: &[StoredTemplateLink],
        is_full: bool,
        now: i64,
        rev: i64,
    ) -> Result<(), AuthzError> {
        let table = self.tables.template_links_table();
        let deduped = dedup_last(links, |l| l.link_id.as_str());
        for chunk in deduped.chunks(DELTA_EDGE_CHUNK) {
            if !is_full {
                let ids: Vec<&str> = chunk.iter().map(|l| l.link_id.as_str()).collect();
                let mut idx = 1;
                let mut vals = Vec::with_capacity(ids.len());
                let cond = build_id_conds(backend, "link_id", &ids, &mut idx, &mut vals);
                tx.execute_raw(Statement::from_sql_and_values(
                    backend,
                    format!("DELETE FROM {table} WHERE {cond}"),
                    vals,
                ))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta del template link failed: {err}"))
                })?;
            }
            let mut idx = 1;
            let mut row_phs = Vec::with_capacity(chunk.len());
            let mut vals = Vec::with_capacity(chunk.len() * 17);
            for link in chunk {
                row_phs.push(row_placeholders(backend, 17, &mut idx));
                vals.extend([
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
                    SeaValue::from(rev),
                    SeaValue::from(now),
                    SeaValue::from(Some("sync".to_owned())),
                    SeaValue::from(Some("system".to_owned())),
                    SeaValue::from(now),
                    SeaValue::from(Some("sync".to_owned())),
                    SeaValue::from(Some("system".to_owned())),
                ]);
            }
            let ins_sql = format!(
                "INSERT INTO {table} (link_id, template_id, principal_type, principal_id, resource_type, resource_id, expires_at_us, granted_by_type, granted_by_id, reason, revision, created_at, created_by_id, created_by_type, updated_at, updated_by_id, updated_by_type) VALUES {}",
                row_phs.join(", ")
            );
            tx.execute_raw(Statement::from_sql_and_values(backend, ins_sql, vals))
                .await
                .map_err(|err| {
                    AuthzError::Unavailable(format!("apply_delta ins template link failed: {err}"))
                })?;
        }
        Ok(())
    }
}
