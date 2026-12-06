use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::schema::{
    bind_statement, db_err, decode_role_row, now_ms, IAM_ROLES_TABLE, IAM_USER_ROLES_TABLE,
};
use crate::mesh::iam::store::{
    build_assignment, normalize_role_ids, validate_non_empty, UserRoleFilter, UserRolePage,
};
use crate::mesh::iam::types::IamRole;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait, Value};
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn assign_role(
    db: &DatabaseConnection,
    user_id: &str,
    tenant_id: &str,
    role_id: &str,
) -> Result<bool, IamError> {
    validate_non_empty("user_id", user_id)?;
    validate_non_empty("tenant_id", tenant_id)?;
    validate_non_empty("role_id", role_id)?;
    let backend = db.get_database_backend();
    let txn = db.begin().await.map_err(db_err("assign_role begin"))?;

    let role_check = format!("SELECT id FROM {IAM_ROLES_TABLE} WHERE id = ?");
    if txn
        .query_one_raw(bind_statement(backend, &role_check, vec![role_id.into()]))
        .await
        .map_err(db_err("assign_role check role"))?
        .is_none()
    {
        return Err(IamError::invalid(format!(
            "role `{role_id}` does not exist"
        )));
    }

    let exists_sql = format!(
        "SELECT role_id FROM {IAM_USER_ROLES_TABLE} \
         WHERE user_id = ? AND tenant_id = ? AND role_id = ?"
    );
    if txn
        .query_one_raw(bind_statement(
            backend,
            &exists_sql,
            vec![user_id.into(), tenant_id.into(), role_id.into()],
        ))
        .await
        .map_err(db_err("assign_role check existing"))?
        .is_some()
    {
        txn.commit().await.map_err(db_err("assign_role commit"))?;
        return Ok(false);
    }

    let insert_sql = format!(
        "INSERT INTO {IAM_USER_ROLES_TABLE} (user_id, tenant_id, role_id, created_at) \
         VALUES (?, ?, ?, ?)"
    );
    txn.execute_raw(bind_statement(
        backend,
        &insert_sql,
        vec![
            user_id.into(),
            tenant_id.into(),
            role_id.into(),
            now_ms().into(),
        ],
    ))
    .await
    .map_err(db_err("assign_role insert"))?;
    txn.commit().await.map_err(db_err("assign_role commit"))?;
    Ok(true)
}

pub(super) async fn unassign_role(
    db: &DatabaseConnection,
    user_id: &str,
    tenant_id: &str,
    role_id: &str,
) -> Result<bool, IamError> {
    validate_non_empty("user_id", user_id)?;
    validate_non_empty("tenant_id", tenant_id)?;
    validate_non_empty("role_id", role_id)?;
    let sql = format!(
        "DELETE FROM {IAM_USER_ROLES_TABLE} WHERE user_id = ? AND tenant_id = ? AND role_id = ?"
    );
    let res = db
        .execute_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![user_id.into(), tenant_id.into(), role_id.into()],
        ))
        .await
        .map_err(db_err("unassign_role"))?;
    Ok(res.rows_affected() > 0)
}

pub(super) async fn set_user_roles(
    db: &DatabaseConnection,
    user_id: &str,
    tenant_id: &str,
    role_ids: &[String],
) -> Result<Vec<String>, IamError> {
    validate_non_empty("user_id", user_id)?;
    validate_non_empty("tenant_id", tenant_id)?;
    let normalized = normalize_role_ids(role_ids)?;
    let backend = db.get_database_backend();
    let txn = db.begin().await.map_err(db_err("set_user_roles begin"))?;

    let role_check = format!("SELECT id FROM {IAM_ROLES_TABLE} WHERE id = ?");
    for rid in &normalized {
        if txn
            .query_one_raw(bind_statement(
                backend,
                &role_check,
                vec![rid.clone().into()],
            ))
            .await
            .map_err(db_err("set_user_roles check role"))?
            .is_none()
        {
            return Err(IamError::invalid(format!("role `{rid}` does not exist")));
        }
    }

    let del_sql = format!("DELETE FROM {IAM_USER_ROLES_TABLE} WHERE user_id = ? AND tenant_id = ?");
    txn.execute_raw(bind_statement(
        backend,
        &del_sql,
        vec![user_id.into(), tenant_id.into()],
    ))
    .await
    .map_err(db_err("set_user_roles delete"))?;

    let now = now_ms();
    let ins_sql = format!(
        "INSERT INTO {IAM_USER_ROLES_TABLE} (user_id, tenant_id, role_id, created_at) \
         VALUES (?, ?, ?, ?)"
    );
    for rid in &normalized {
        txn.execute_raw(bind_statement(
            backend,
            &ins_sql,
            vec![
                user_id.into(),
                tenant_id.into(),
                rid.clone().into(),
                now.into(),
            ],
        ))
        .await
        .map_err(db_err("set_user_roles insert"))?;
    }

    txn.commit()
        .await
        .map_err(db_err("set_user_roles commit"))?;
    Ok(normalized)
}

pub(super) async fn list_user_roles(
    db: &DatabaseConnection,
    user_id: &str,
    tenant_id: &str,
) -> Result<Vec<IamRole>, IamError> {
    validate_non_empty("user_id", user_id)?;
    validate_non_empty("tenant_id", tenant_id)?;
    let sql = format!(
        "SELECT r.id, r.slug, r.name, r.description, r.is_super_admin, r.permissions_json, r.version \
         FROM {IAM_USER_ROLES_TABLE} b \
         INNER JOIN {IAM_ROLES_TABLE} r ON r.id = b.role_id \
         WHERE b.user_id = ? AND b.tenant_id = ? \
         ORDER BY r.slug, r.id"
    );
    let rows = db
        .query_all_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![user_id.into(), tenant_id.into()],
        ))
        .await
        .map_err(db_err("list_user_roles"))?;
    rows.iter().map(decode_role_row).collect()
}

pub(super) async fn list_user_role_bindings(
    db: &DatabaseConnection,
    filter: UserRoleFilter,
    offset: u64,
    limit: u64,
) -> Result<UserRolePage, IamError> {
    let backend = db.get_database_backend();
    let mut clauses: Vec<String> = Vec::new();
    let mut values: Vec<Value> = Vec::new();
    if let Some(uid) = filter.user_id.as_deref().filter(|s| !s.is_empty()) {
        clauses.push("b.user_id = ?".to_owned());
        values.push(uid.into());
    }
    if let Some(tid) = filter.tenant_id.as_deref().filter(|s| !s.is_empty()) {
        clauses.push("b.tenant_id = ?".to_owned());
        values.push(tid.into());
    }
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    let sql = format!(
        "SELECT b.user_id, b.tenant_id, \
                r.id, r.slug, r.name, r.description, r.is_super_admin, r.permissions_json, r.version \
         FROM {IAM_USER_ROLES_TABLE} b \
         INNER JOIN {IAM_ROLES_TABLE} r ON r.id = b.role_id{where_sql} \
         ORDER BY b.user_id, b.tenant_id, r.slug, r.id"
    );
    let rows = db
        .query_all_raw(bind_statement(backend, &sql, values))
        .await
        .map_err(db_err("list_user_role_bindings"))?;

    let mut grouped: BTreeMap<(String, String), Vec<IamRole>> = BTreeMap::new();
    for row in rows {
        let uid = row
            .try_get_by_index::<String>(0)
            .map_err(db_err("decode binding user_id"))?;
        let tid = row
            .try_get_by_index::<String>(1)
            .map_err(db_err("decode binding tenant_id"))?;
        let super_i64 = row
            .try_get_by_index::<i32>(6)
            .map(i64::from)
            .or_else(|_| row.try_get_by_index::<i64>(6))
            .map_err(db_err("decode binding role super"))?;
        let perms_raw = row
            .try_get_by_index::<String>(7)
            .map_err(db_err("decode binding role perms"))?;
        let permissions: Vec<String> = serde_json::from_str(&perms_raw)
            .map_err(|err| IamError::storage(format!("decode binding perms_json: {err}")))?;
        let version_i64 = row
            .try_get_by_index::<i64>(8)
            .map_err(db_err("decode binding role version"))?;
        let role = IamRole {
            id: row
                .try_get_by_index::<String>(2)
                .map_err(db_err("decode binding role id"))?,
            slug: row
                .try_get_by_index::<String>(3)
                .map_err(db_err("decode binding role slug"))?,
            name: row
                .try_get_by_index::<String>(4)
                .map_err(db_err("decode binding role name"))?,
            description: row
                .try_get_by_index::<Option<String>>(5)
                .map_err(db_err("decode binding role desc"))?,
            is_super_admin: super_i64 != 0,
            permissions,
            version: u64::try_from(version_i64).unwrap_or(0),
        };
        grouped.entry((uid, tid)).or_default().push(role);
    }

    let matched: Vec<_> = grouped
        .into_iter()
        .map(|((uid, tid), roles)| build_assignment(uid, tid, roles))
        .filter(|item| filter.matches(item))
        .collect();
    let total = u64::try_from(matched.len()).unwrap_or(u64::MAX);
    let start = usize::try_from(offset).unwrap_or(usize::MAX);
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let items = matched.into_iter().skip(start).take(take).collect();
    Ok(UserRolePage { items, total })
}

pub(super) async fn list_role_assignees(
    db: &DatabaseConnection,
    role_id: &str,
) -> Result<Vec<(String, String)>, IamError> {
    validate_non_empty("role_id", role_id)?;
    let sql = format!(
        "SELECT user_id, tenant_id FROM {IAM_USER_ROLES_TABLE} WHERE role_id = ? \
         ORDER BY user_id, tenant_id"
    );
    let rows = db
        .query_all_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![role_id.into()],
        ))
        .await
        .map_err(db_err("list_role_assignees"))?;
    let mut assignees = BTreeSet::new();
    for row in rows {
        let uid = row
            .try_get_by_index::<String>(0)
            .map_err(db_err("list_role_assignees decode user_id"))?;
        let tid = row
            .try_get_by_index::<String>(1)
            .map_err(db_err("list_role_assignees decode tenant_id"))?;
        assignees.insert((uid, tid));
    }
    Ok(assignees.into_iter().collect())
}

pub(super) async fn revoke_user_all(
    db: &DatabaseConnection,
    user_id: &str,
) -> Result<u64, IamError> {
    validate_non_empty("user_id", user_id)?;
    let sql = format!("DELETE FROM {IAM_USER_ROLES_TABLE} WHERE user_id = ?");
    let res = db
        .execute_raw(bind_statement(
            db.get_database_backend(),
            &sql,
            vec![user_id.into()],
        ))
        .await
        .map_err(db_err("revoke_user_all"))?;
    Ok(res.rows_affected())
}
