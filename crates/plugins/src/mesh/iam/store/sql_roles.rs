use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::schema::{
    bind_statement, db_err, decode_role_row, now_ms, IAM_ROLES_TABLE, IAM_USER_ROLES_TABLE,
};
use crate::mesh::iam::store::{
    next_version, validate_and_normalize_role, validate_non_empty, RoleFilter, RolePage,
};
use crate::mesh::iam::types::{DeletedRole, IamRole};
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait, Value};
use std::collections::BTreeSet;

pub(super) async fn upsert_role(
    db: &DatabaseConnection,
    role: IamRole,
) -> Result<IamRole, IamError> {
    let mut role = validate_and_normalize_role(role)?;
    let perms_json = serde_json::to_string(&role.permissions)
        .map_err(|err| IamError::storage(format!("encode role permissions: {err}")))?;
    let now = now_ms();
    let backend = db.get_database_backend();
    let txn = db.begin().await.map_err(db_err("upsert_role begin"))?;

    let conflict_sql = format!("SELECT id FROM {IAM_ROLES_TABLE} WHERE slug = ? AND id <> ?");
    if txn
        .query_one_raw(bind_statement(
            backend,
            &conflict_sql,
            vec![role.slug.clone().into(), role.id.clone().into()],
        ))
        .await
        .map_err(db_err("upsert_role check slug"))?
        .is_some()
    {
        return Err(IamError::invalid(format!(
            "role slug `{}` already exists",
            role.slug
        )));
    }

    let select_sql = format!("SELECT version FROM {IAM_ROLES_TABLE} WHERE id = ?");
    let existing = txn
        .query_one_raw(bind_statement(
            backend,
            &select_sql,
            vec![role.id.clone().into()],
        ))
        .await
        .map_err(db_err("upsert_role select"))?;

    let existing_ver = match existing {
        Some(row) => {
            let v = row
                .try_get_by_index::<i64>(0)
                .map_err(db_err("upsert_role decode version"))?;
            Some(u64::try_from(v).unwrap_or(0))
        }
        None => None,
    };
    role.version = next_version(existing_ver, role.version);
    let version_i64 = i64::try_from(role.version).unwrap_or(i64::MAX);
    let is_super: i32 = i32::from(role.is_super_admin);

    if existing_ver.is_some() {
        let update_sql = format!(
            "UPDATE {IAM_ROLES_TABLE} \
             SET slug = ?, name = ?, description = ?, is_super_admin = ?, \
                 permissions_json = ?, version = ?, updated_at = ? \
             WHERE id = ?"
        );
        txn.execute_raw(bind_statement(
            backend,
            &update_sql,
            vec![
                role.slug.clone().into(),
                role.name.clone().into(),
                role.description.clone().into(),
                is_super.into(),
                perms_json.into(),
                version_i64.into(),
                now.into(),
                role.id.clone().into(),
            ],
        ))
        .await
        .map_err(db_err("upsert_role update"))?;
    } else {
        let insert_sql = format!(
            "INSERT INTO {IAM_ROLES_TABLE} \
             (id, slug, name, description, is_super_admin, permissions_json, version, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)"
        );
        txn.execute_raw(bind_statement(
            backend,
            &insert_sql,
            vec![
                role.id.clone().into(),
                role.slug.clone().into(),
                role.name.clone().into(),
                role.description.clone().into(),
                is_super.into(),
                perms_json.into(),
                version_i64.into(),
                now.into(),
            ],
        ))
        .await
        .map_err(db_err("upsert_role insert"))?;
    }

    txn.commit().await.map_err(db_err("upsert_role commit"))?;
    Ok(role)
}

pub(super) async fn get_role(
    db: &DatabaseConnection,
    role_id: &str,
) -> Result<Option<IamRole>, IamError> {
    validate_non_empty("role_id", role_id)?;
    let sql = format!(
        "SELECT id, slug, name, description, is_super_admin, permissions_json, version \
         FROM {IAM_ROLES_TABLE} WHERE id = ?"
    );
    let row = db
        .query_one_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![role_id.into()],
        ))
        .await
        .map_err(db_err("get_role"))?;
    row.as_ref().map(decode_role_row).transpose()
}

pub(super) async fn get_role_by_slug(
    db: &DatabaseConnection,
    slug: &str,
) -> Result<Option<IamRole>, IamError> {
    validate_non_empty("slug", slug)?;
    let sql = format!(
        "SELECT id, slug, name, description, is_super_admin, permissions_json, version \
         FROM {IAM_ROLES_TABLE} WHERE slug = ?"
    );
    let row = db
        .query_one_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![slug.into()],
        ))
        .await
        .map_err(db_err("get_role_by_slug"))?;
    row.as_ref().map(decode_role_row).transpose()
}

pub(super) async fn list_roles(
    db: &DatabaseConnection,
    filter: RoleFilter,
    offset: u64,
    limit: u64,
) -> Result<RolePage, IamError> {
    let backend = db.get_database_backend();
    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    if let Some(is_super) = filter.is_super_admin {
        clauses.push("is_super_admin = ?".to_owned());
        values.push(i32::from(is_super).into());
    }
    if let Some(q) = filter
        .search
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
    {
        let pattern = format!("%{}%", q.to_ascii_lowercase());
        clauses.push(
            "(LOWER(id) LIKE ? OR LOWER(slug) LIKE ? OR LOWER(name) LIKE ? OR LOWER(COALESCE(description, '')) LIKE ?)"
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

    let count_sql = format!("SELECT COUNT(*) FROM {IAM_ROLES_TABLE}{where_sql}");
    let count_row = db
        .query_one_raw(bind_statement(backend, &count_sql, values.clone()))
        .await
        .map_err(db_err("list_roles count"))?;
    let total = match count_row {
        Some(row) => {
            let n = row
                .try_get_by_index::<i64>(0)
                .map_err(db_err("list_roles decode count"))?;
            u64::try_from(n).unwrap_or(0)
        }
        None => 0,
    };
    if limit == 0 || total == 0 {
        return Ok(RolePage {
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
        "SELECT id, slug, name, description, is_super_admin, permissions_json, version \
         FROM {IAM_ROLES_TABLE}{where_sql} ORDER BY slug, id LIMIT ? OFFSET ?"
    );
    let rows = db
        .query_all_raw(bind_statement(backend, &select_sql, query_values))
        .await
        .map_err(db_err("list_roles"))?;
    let items = rows
        .iter()
        .map(decode_role_row)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RolePage { items, total })
}

pub(super) async fn delete_role(
    db: &DatabaseConnection,
    role_id: &str,
) -> Result<DeletedRole, IamError> {
    validate_non_empty("role_id", role_id)?;
    let backend = db.get_database_backend();
    let txn = db.begin().await.map_err(db_err("delete_role begin"))?;

    let select_sql =
        format!("SELECT user_id, tenant_id FROM {IAM_USER_ROLES_TABLE} WHERE role_id = ?");
    let rows = txn
        .query_all_raw(bind_statement(backend, &select_sql, vec![role_id.into()]))
        .await
        .map_err(db_err("delete_role select assignees"))?;
    let mut affected = BTreeSet::new();
    for row in rows {
        let uid = row
            .try_get_by_index::<String>(0)
            .map_err(db_err("delete_role decode user_id"))?;
        let tid = row
            .try_get_by_index::<String>(1)
            .map_err(db_err("delete_role decode tenant_id"))?;
        affected.insert((uid, tid));
    }

    let del_bindings = format!("DELETE FROM {IAM_USER_ROLES_TABLE} WHERE role_id = ?");
    txn.execute_raw(bind_statement(backend, &del_bindings, vec![role_id.into()]))
        .await
        .map_err(db_err("delete_role delete bindings"))?;

    let del_role = format!("DELETE FROM {IAM_ROLES_TABLE} WHERE id = ?");
    let res = txn
        .execute_raw(bind_statement(backend, &del_role, vec![role_id.into()]))
        .await
        .map_err(db_err("delete_role delete role"))?;

    txn.commit().await.map_err(db_err("delete_role commit"))?;
    Ok(DeletedRole {
        existed: res.rows_affected() > 0,
        affected_users: affected.into_iter().collect(),
    })
}
