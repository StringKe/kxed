//! 存量 `kxed_auth_passkeys` 一键幂等导入至 `<p>_user_credentials(credential_type='passkey')`。

use super::catalog::{is_table_present, map_err, resolve_user_id};
use crate::identity::compat::UtcTimestamp;
use crate::identity::error::IdentityError;
use crate::identity::model::{CredentialStatus, CredentialType, PasskeyMeta, UserCredential};
use crate::identity::store::sql::SqlIdentityStore;
use crate::identity::store::IdentityTables;
use crate::seaorm::dialect;
use crate::seaorm::sql::statement;
use kxed_core::database::validate_table_name;
use sea_orm::{ConnectionTrait, DatabaseConnection, TransactionTrait};
use serde::{Deserialize, Serialize};

/// 存量 Passkey 凭据迁移统计报告。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegacyPasskeyMigrateReport {
    pub source_table_missing: bool,
    pub total_scanned: u64,
    pub migrated: u64,
    pub skipped_existing: u64,
    pub skipped_unresolved: u64,
}

/// 一键幂等导入 `kxed_auth_passkeys` 至 `<p>_user_credentials`，完整保留 `sign_count` 与 `lookup_hash`。
pub async fn migrate_legacy_passkeys(
    db: &DatabaseConnection,
    legacy_table: &str,
    target_tables: &IdentityTables,
) -> Result<LegacyPasskeyMigrateReport, IdentityError> {
    validate_table_name(legacy_table)
        .map_err(|err| IdentityError::Configuration(err.to_string()))?;
    target_tables.validate()?;
    let sql_dialect = dialect(db).await.map_err(map_err)?;
    if !is_table_present(db, sql_dialect, legacy_table).await? {
        return Ok(LegacyPasskeyMigrateReport {
            source_table_missing: true,
            ..Default::default()
        });
    }
    let backend = db.get_database_backend();
    let sql = format!(
        "SELECT id, subject, credential_id_hash, credential_id_b64, passkey_json, name, \
         transports, sign_count, created_at, last_used_at FROM {legacy_table} ORDER BY id ASC"
    );
    let rows = db
        .query_all_raw(statement(backend, &sql, vec![]))
        .await
        .map_err(map_err)?;
    let store = SqlIdentityStore::new(db.clone(), target_tables.clone());
    let tx = db.begin().await.map_err(map_err)?;
    let mut report = LegacyPasskeyMigrateReport {
        total_scanned: rows.len() as u64,
        ..Default::default()
    };
    let fallback_now = UtcTimestamp::now();

    for row in rows {
        let id: i64 = row.try_get("", "id").map_err(map_err)?;
        let subject: String = row.try_get("", "subject").map_err(map_err)?;
        let cred_hash: String = row.try_get("", "credential_id_hash").map_err(map_err)?;
        let cred_b64: String = row.try_get("", "credential_id_b64").map_err(map_err)?;
        let passkey_json: String = row.try_get("", "passkey_json").map_err(map_err)?;
        let name: String = row.try_get("", "name").map_err(map_err)?;
        let transports_raw: String = row.try_get("", "transports").map_err(map_err)?;
        let sign_count_i64: i64 = row.try_get("", "sign_count").map_err(map_err)?;
        let created_at_secs: i64 = row.try_get("", "created_at").map_err(map_err)?;
        let last_used_secs: Option<i64> = row.try_get("", "last_used_at").map_err(map_err)?;

        let Some(user_id) = resolve_user_id(&tx, &target_tables.users, &subject).await? else {
            report.skipped_unresolved += 1;
            continue;
        };
        if store
            .find_credential_by_lookup_in_tx(&tx, CredentialType::Passkey, &cred_hash)
            .await?
            .is_some()
            || store.find_credential_by_id_in_tx(&tx, id).await?.is_some()
        {
            report.skipped_existing += 1;
            continue;
        }
        let transports: Vec<String> = serde_json::from_str(&transports_raw).unwrap_or_default();
        let sign_count = u32::try_from(sign_count_i64).unwrap_or(0);
        let meta = PasskeyMeta {
            credential_id_b64: cred_b64,
            passkey_json,
            transports,
            sign_count,
            aaguid: None,
        };
        let public_data_json = serde_json::to_string(&meta)
            .map_err(|err| IdentityError::invalid_input("passkey_meta", err.to_string()))?;
        let created_at = if created_at_secs > 0 {
            UtcTimestamp::from_unix_secs(created_at_secs)
        } else {
            fallback_now
        };
        let last_used_at = last_used_secs
            .filter(|s| *s > 0)
            .map(UtcTimestamp::from_unix_secs);
        let cred = UserCredential {
            id,
            user_id,
            credential_type: CredentialType::Passkey,
            label: (!name.is_empty()).then_some(name),
            key_prefix: None,
            secret_hash: None,
            secret_enc: None,
            public_data_json: Some(public_data_json),
            status: CredentialStatus::Active,
            is_must_rotate: false,
            active_singleton_key: None,
            lookup_hash: Some(cred_hash),
            last_used_at,
            expires_at: None,
            revoked_at: None,
            created_at,
            created_by_id: None,
            created_by_type: None,
            updated_at: last_used_at.unwrap_or(created_at),
            updated_by_id: None,
            updated_by_type: None,
            deleted_at: None,
            deleted_by_id: None,
            deleted_by_type: None,
        };
        match store.insert_credential_in_tx(&tx, cred).await {
            Ok(_) => report.migrated += 1,
            Err(IdentityError::Conflict(_)) => report.skipped_existing += 1,
            Err(err) => return Err(err),
        }
    }
    tx.commit().await.map_err(map_err)?;
    Ok(report)
}
