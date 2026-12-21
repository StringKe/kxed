//! 存量 `kxed_oauth_identities` 一键幂等导入至 `<p>_user_identities`。

use super::catalog::{map_err, resolve_user_id, row_bool, table_columns};
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{IdentityStatus, IdentityType, UserIdentity};
use crate::identity::store::sql::SqlIdentityStore;
use crate::identity::store::IdentityTables;
use crate::seaorm::dialect;
use crate::seaorm::sql::statement;
use kxed_core::database::validate_table_name;
use kxed_utils::id::next_id_i64;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};
use serde::{Deserialize, Serialize};

/// 存量 OAuth 身份迁移统计报告。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyOAuthMigrateReport {
    pub source_table_missing: bool,
    pub total_scanned: u64,
    pub migrated: u64,
    pub skipped_existing: u64,
    pub skipped_unresolved: u64,
}

/// 一键幂等导入 `kxed_oauth_identities`（兼容含/不含 `scope` 列）至 `<p>_user_identities`。
pub async fn migrate_legacy_oauth_identities(
    db: &DatabaseConnection,
    legacy_table: &str,
    target_tables: &IdentityTables,
    default_scope: &str,
) -> Result<LegacyOAuthMigrateReport, IdentityError> {
    validate_table_name(legacy_table)
        .map_err(|err| IdentityError::Configuration(err.to_string()))?;
    target_tables.validate()?;
    let sql_dialect = dialect(db).await.map_err(map_err)?;
    let cols = table_columns(db, sql_dialect, legacy_table).await?;
    if cols.is_empty() {
        return Ok(LegacyOAuthMigrateReport {
            source_table_missing: true,
            ..Default::default()
        });
    }
    let has_scope = cols.contains("scope");
    let backend = db.get_database_backend();
    let select_sql = if has_scope {
        format!(
            "SELECT id, scope, provider, external_sub, subject, email, email_verified, profile, linked_at \
             FROM {legacy_table} ORDER BY id ASC"
        )
    } else {
        format!(
            "SELECT id, provider, external_sub, subject, email, email_verified, profile, linked_at \
             FROM {legacy_table} ORDER BY id ASC"
        )
    };
    let rows = db
        .query_all_raw(statement(backend, &select_sql, vec![]))
        .await
        .map_err(map_err)?;
    let store = SqlIdentityStore::new(db.clone(), target_tables.clone());
    let tx = db.begin().await.map_err(map_err)?;
    let mut report = LegacyOAuthMigrateReport {
        total_scanned: rows.len() as u64,
        ..Default::default()
    };
    let fallback_now = UtcTimestamp::now();

    for row in rows {
        let provider: String = row.try_get("", "provider").map_err(map_err)?;
        let external_sub: String = row.try_get("", "external_sub").map_err(map_err)?;
        let subject: String = row.try_get("", "subject").map_err(map_err)?;
        let email: Option<String> = row.try_get("", "email").map_err(map_err)?;
        let email_verified = row_bool(&row, "email_verified")?;
        let profile: String = row.try_get("", "profile").map_err(map_err)?;
        let linked_at: i64 = row.try_get("", "linked_at").map_err(map_err)?;
        let raw_scope: String = if has_scope {
            row.try_get("", "scope").map_err(map_err)?
        } else {
            String::new()
        };
        let scope_key = if raw_scope.trim().is_empty() {
            default_scope.to_owned()
        } else {
            raw_scope
        };
        let Some(identity_type) = map_oauth_provider(&provider) else {
            report.skipped_unresolved += 1;
            continue;
        };
        let Some(user_id) = resolve_user_id(&tx, &target_tables.users, &subject).await? else {
            report.skipped_unresolved += 1;
            continue;
        };
        if store
            .find_identity_by_key_in_tx(&tx, &scope_key, &identity_type, &external_sub)
            .await?
            .is_some()
        {
            report.skipped_existing += 1;
            continue;
        }
        let ts = if linked_at > 0 {
            UtcTimestamp::from_unix_secs(linked_at)
        } else {
            fallback_now
        };
        let meta_json = serde_json::json!({
            "email": email,
            "email_verified": email_verified,
            "profile": profile,
        })
        .to_string();
        let identity = UserIdentity {
            id: next_id_i64(),
            user_id,
            scope_key,
            identity_type,
            identifier_key: Some(external_sub.clone()),
            identifier_raw: Some(external_sub),
            erased_hash: None,
            erased_lock_hash: None,
            is_primary: false,
            verified_at: Some(ts),
            verified_source: Some(format!("legacy_oauth:{provider}")),
            status: IdentityStatus::Active,
            unbound_at: None,
            active_slot_key: None,
            meta_json: Some(meta_json),
            created_at: ts,
            created_by_id: None,
            created_by_type: None,
            updated_at: ts,
            updated_by_id: None,
            updated_by_type: None,
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        match store.insert_identity_in_tx(&tx, identity).await {
            Ok(_) => report.migrated += 1,
            Err(IdentityError::IdentityAlreadyBound | IdentityError::Conflict(_)) => {
                report.skipped_existing += 1;
            }
            Err(err) => return Err(err),
        }
    }
    tx.commit().await.map_err(map_err)?;
    Ok(report)
}

fn map_oauth_provider(raw: &str) -> Option<IdentityType> {
    let lower = raw.trim().to_ascii_lowercase();
    match lower.as_str() {
        "google" => Some(IdentityType::Google),
        "apple" => Some(IdentityType::Apple),
        "facebook" => Some(IdentityType::Facebook),
        "telegram" => Some(IdentityType::Telegram),
        other if !other.is_empty() && other.len() + 5 <= 32 => {
            Some(IdentityType::Oidc(other.to_owned()))
        }
        _ => None,
    }
}
