use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::schema::{
    bind_statement, db_err, decode_app_row, decode_grant_row, now_ms, IAM_APPS_TABLE,
    IAM_GRANTS_TABLE,
};
use crate::mesh::iam::store::{validate_manifest, validate_non_empty, GrantFilter, GrantPage};
use crate::mesh::iam::types::{AppGrant, AppManifest};
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement, TransactionTrait, Value};

pub(super) async fn list_grants(
    db: &DatabaseConnection,
    filter: GrantFilter,
    offset: u64,
    limit: u64,
) -> Result<GrantPage, IamError> {
    let backend = db.get_database_backend();
    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    if let Some(uid) = filter.user_id.filter(|s| !s.is_empty()) {
        clauses.push("user_id = ?".to_owned());
        values.push(uid.into());
    }
    if let Some(tid) = filter.tenant_id.filter(|s| !s.is_empty()) {
        clauses.push("tenant_id = ?".to_owned());
        values.push(tid.into());
    }
    if let Some(slug) = filter.app_slug.filter(|s| !s.is_empty()) {
        clauses.push("app_slug = ?".to_owned());
        values.push(slug.into());
    }
    if let Some(q) = filter.search.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty()) {
        let pattern = format!("%{}%", q.to_ascii_lowercase());
        clauses.push(
            "(LOWER(user_id) LIKE ? OR LOWER(tenant_id) LIKE ? OR LOWER(app_slug) LIKE ? OR LOWER(role) LIKE ?)"
                .to_owned(),
        );
        for _ in 0..4 {
            values.push(pattern.clone().into());
        }
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };

    let count_sql = format!("SELECT COUNT(*) FROM {IAM_GRANTS_TABLE}{where_sql}");
    let count_row = db
        .query_one_raw(bind_statement(backend, &count_sql, values.clone()))
        .await
        .map_err(db_err("list_grants count"))?;
    let total = match count_row {
        Some(row) => {
            let n = row
                .try_get_by_index::<i64>(0)
                .map_err(db_err("list_grants decode count"))?;
            u64::try_from(n).unwrap_or(0)
        }
        None => 0,
    };
    if limit == 0 || total == 0 {
        return Ok(GrantPage {
            items: Vec::new(),
            total,
        });
    }

    let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
    let offset_i64 = i64::try_from(offset).unwrap_or(i64::MAX);
    let mut query_values = values;
    query_values.push(limit_i64.into());
    query_values.push(offset_i64.into());
    let select_sql = format!(
        "SELECT user_id, tenant_id, app_slug, role, permissions_json, version \
         FROM {IAM_GRANTS_TABLE}{where_sql} \
         ORDER BY user_id, tenant_id, app_slug LIMIT ? OFFSET ?"
    );
    let rows = db
        .query_all_raw(bind_statement(backend, &select_sql, query_values))
        .await
        .map_err(db_err("list_grants"))?;
    let items = rows
        .iter()
        .map(decode_grant_row)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(GrantPage { items, total })
}

pub(super) async fn get_grant(
    db: &DatabaseConnection,
    user_id: &str,
    tenant_id: &str,
    app_slug: &str,
) -> Result<Option<AppGrant>, IamError> {
    validate_non_empty("user_id", user_id)?;
    validate_non_empty("tenant_id", tenant_id)?;
    validate_non_empty("app_slug", app_slug)?;
    let sql = format!(
        "SELECT user_id, tenant_id, app_slug, role, permissions_json, version \
         FROM {IAM_GRANTS_TABLE} WHERE user_id = ? AND tenant_id = ? AND app_slug = ?"
    );
    let row = db
        .query_one_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![user_id.into(), tenant_id.into(), app_slug.into()],
        ))
        .await
        .map_err(db_err("get_grant"))?;
    row.as_ref().map(decode_grant_row).transpose()
}

pub(super) async fn load_apps(db: &DatabaseConnection) -> Result<Vec<AppManifest>, IamError> {
    let sql = format!(
        "SELECT app_slug, display_name, admin_url, description, icon, \
                category, parent, sort_order, roles_json, permissions_json \
         FROM {IAM_APPS_TABLE} ORDER BY sort_order, app_slug"
    );
    let rows = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .map_err(db_err("list_apps"))?;
    rows.iter().map(decode_app_row).collect()
}

pub(super) async fn register_app(
    db: &DatabaseConnection,
    manifest: AppManifest,
) -> Result<(), IamError> {
    validate_manifest(&manifest)?;
    let roles_json = serde_json::to_string(&manifest.roles)
        .map_err(|err| IamError::storage(format!("encode roles: {err}")))?;
    let perms_json = serde_json::to_string(&manifest.permissions)
        .map_err(|err| IamError::storage(format!("encode permissions: {err}")))?;
    let now = now_ms();
    let backend = db.get_database_backend();
    let txn = db.begin().await.map_err(db_err("register_app begin"))?;

    let check_sql = format!("SELECT app_slug FROM {IAM_APPS_TABLE} WHERE app_slug = ?");
    let exists = txn
        .query_one_raw(bind_statement(
            backend,
            &check_sql,
            vec![manifest.app_slug.clone().into()],
        ))
        .await
        .map_err(db_err("register_app check"))?
        .is_some();

    if exists {
        let update_sql = format!(
            "UPDATE {IAM_APPS_TABLE} \
             SET display_name = ?, admin_url = ?, description = ?, icon = ?, \
                 category = ?, parent = ?, sort_order = ?, \
                 roles_json = ?, permissions_json = ?, updated_at = ? \
             WHERE app_slug = ?"
        );
        txn.execute_raw(bind_statement(
            backend,
            &update_sql,
            vec![
                manifest.display_name.into(),
                manifest.admin_url.into(),
                manifest.description.into(),
                manifest.icon.into(),
                manifest.category.into(),
                manifest.parent.into(),
                manifest.sort_order.into(),
                roles_json.into(),
                perms_json.into(),
                now.into(),
                manifest.app_slug.into(),
            ],
        ))
        .await
        .map_err(db_err("register_app update"))?;
    } else {
        let insert_sql = format!(
            "INSERT INTO {IAM_APPS_TABLE} \
             (app_slug, display_name, admin_url, description, icon, \
              category, parent, sort_order, roles_json, permissions_json, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
        );
        txn.execute_raw(bind_statement(
            backend,
            &insert_sql,
            vec![
                manifest.app_slug.into(),
                manifest.display_name.into(),
                manifest.admin_url.into(),
                manifest.description.into(),
                manifest.icon.into(),
                manifest.category.into(),
                manifest.parent.into(),
                manifest.sort_order.into(),
                roles_json.into(),
                perms_json.into(),
                now.into(),
            ],
        ))
        .await
        .map_err(db_err("register_app insert"))?;
    }

    txn.commit().await.map_err(db_err("register_app commit"))?;
    Ok(())
}

pub(super) async fn remove_app(db: &DatabaseConnection, app_slug: &str) -> Result<bool, IamError> {
    validate_non_empty("app_slug", app_slug)?;
    let sql = format!("DELETE FROM {IAM_APPS_TABLE} WHERE app_slug = ?");
    let res = db
        .execute_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![app_slug.into()],
        ))
        .await
        .map_err(db_err("remove_app"))?;
    Ok(res.rows_affected() > 0)
}
