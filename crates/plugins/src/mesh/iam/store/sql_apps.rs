use crate::mesh::iam::error::IamError;
use crate::mesh::iam::store::schema::{
    bind_statement, db_err, decode_app_row, now_ms, IAM_APPS_TABLE,
};
use crate::mesh::iam::store::{validate_manifest, validate_non_empty};
use crate::mesh::iam::types::AppManifest;
use sea_orm::{ConnectionTrait, DatabaseConnection, Statement, TransactionTrait};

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
