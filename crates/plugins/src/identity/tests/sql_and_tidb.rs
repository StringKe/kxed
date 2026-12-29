//! SQLite 与本机真实 TiDB (`127.0.0.1:4100`) 全量 16 条安全并发回归矩阵入口。

use super::{cases_01_04, cases_05_08, cases_09_12, cases_13_14, cases_15_16};
use crate::identity::store::sql::{IdentitySchemaOptions, SqlIdentityStore};
use crate::identity::store::{IdentityTables, SharedIdentityStore};
use sea_orm::Database;
#[cfg(feature = "seaorm-mysql")]
use sea_orm::{ConnectionTrait, DatabaseConnection, DbBackend, Statement};
use std::sync::Arc;

#[cfg(feature = "seaorm-sqlite")]
pub(super) async fn new_sqlite_store() -> SharedIdentityStore {
    let db = Database::connect("sqlite::memory:")
        .await
        .expect("connect sqlite memory");
    let tables = IdentityTables::with_prefix("kxed").expect("valid prefix");
    let store = SqlIdentityStore::new(db, tables);
    store
        .ensure_schema(&IdentitySchemaOptions::all())
        .await
        .expect("ensure sqlite schema");
    Arc::new(store)
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sqlite_security_matrix_all_16_cases() {
    cases_01_04::case_01_concurrent_duplicate_registration(new_sqlite_store().await).await;
    cases_01_04::case_02_normalization_and_case_sensitivity(new_sqlite_store().await).await;
    cases_01_04::case_03_cross_scope_isolation_and_global_username(new_sqlite_store().await).await;
    cases_01_04::case_04_credential_sharing_and_zero_secret_dto(new_sqlite_store().await).await;
    cases_05_08::case_05_guest_lazy_ratelimit_upgrade_purge_forgery(new_sqlite_store().await).await;
    cases_05_08::case_06_unverified_email_oauth_anti_takeover(new_sqlite_store().await).await;
    cases_05_08::case_07_unbind_last_guard_failover_and_rebind(new_sqlite_store().await).await;
    cases_05_08::case_08_password_change_rotates_stamp_and_invalidates_sessions(
        new_sqlite_store().await,
    )
    .await;
    cases_09_12::case_09_absolute_ttl_single_device_and_device_id(new_sqlite_store().await).await;
    cases_09_12::case_10_disable_revoke_and_soft_delete_reopen_clears_permissions(
        new_sqlite_store().await,
    )
    .await;
    cases_09_12::case_11_three_tier_erasure_and_reregistration(new_sqlite_store().await).await;
    cases_09_12::case_12_multi_realm_isolation_and_emergency_ops(new_sqlite_store().await).await;
    cases_13_14::case_13_settings_runtime_policy_overrides(new_sqlite_store().await).await;
    cases_13_14::case_14_oauth_login_csrf_and_session_ticket(new_sqlite_store().await).await;
    cases_15_16::case_15_passkey_totp_apikey_security_guards(new_sqlite_store().await).await;
    cases_15_16::case_16_tenancy_impersonation_and_merge_cycle(new_sqlite_store().await).await;
}

#[cfg(feature = "seaorm-mysql")]
async fn new_tidb_store_with_prefix(db: &DatabaseConnection, prefix: &str) -> SharedIdentityStore {
    let tables = IdentityTables::with_prefix(prefix).expect("valid prefix");
    let store = SqlIdentityStore::new(db.clone(), tables);
    store
        .ensure_schema(&IdentitySchemaOptions::all().with_auth_events_tidb_ttl_days(90))
        .await
        .expect("ensure tidb schema");
    Arc::new(store)
}

#[cfg(feature = "seaorm-mysql")]
#[tokio::test]
#[ignore = "requires local TiDB 127.0.0.1:4100 or KXED_TEST_TIDB_URL"]
async fn tidb_security_matrix_all_16_cases() {
    let base_url = std::env::var("KXED_TEST_TIDB_URL")
        .unwrap_or_else(|_| "mysql://root@127.0.0.1:4100".to_owned());
    let base = base_url.trim_end_matches('/');
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let db_name = format!("test_kxed_id_matrix_r{}_{ts}", std::process::id());
    assert!(
        db_name.starts_with("test_kxed_"),
        "refusing to touch non-test database"
    );

    let admin = Database::connect(format!("{base}/mysql"))
        .await
        .expect("connect tidb admin");
    admin
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("CREATE DATABASE `{db_name}` CHARACTER SET utf8mb4 COLLATE utf8mb4_unicode_ci"),
        ))
        .await
        .expect("create isolated tidb temp db");

    let db = Database::connect(format!("{base}/{db_name}"))
        .await
        .expect("connect isolated tidb temp db");

    let run = async {
        cases_01_04::case_01_concurrent_duplicate_registration(
            new_tidb_store_with_prefix(&db, "c01").await,
        )
        .await;
        cases_01_04::case_02_normalization_and_case_sensitivity(
            new_tidb_store_with_prefix(&db, "c02").await,
        )
        .await;
        cases_01_04::case_03_cross_scope_isolation_and_global_username(
            new_tidb_store_with_prefix(&db, "c03").await,
        )
        .await;
        cases_01_04::case_04_credential_sharing_and_zero_secret_dto(
            new_tidb_store_with_prefix(&db, "c04").await,
        )
        .await;
        cases_05_08::case_05_guest_lazy_ratelimit_upgrade_purge_forgery(
            new_tidb_store_with_prefix(&db, "c05").await,
        )
        .await;
        cases_05_08::case_06_unverified_email_oauth_anti_takeover(
            new_tidb_store_with_prefix(&db, "c06").await,
        )
        .await;
        cases_05_08::case_07_unbind_last_guard_failover_and_rebind(
            new_tidb_store_with_prefix(&db, "c07").await,
        )
        .await;
        cases_05_08::case_08_password_change_rotates_stamp_and_invalidates_sessions(
            new_tidb_store_with_prefix(&db, "c08").await,
        )
        .await;
        cases_09_12::case_09_absolute_ttl_single_device_and_device_id(
            new_tidb_store_with_prefix(&db, "c09").await,
        )
        .await;
        cases_09_12::case_10_disable_revoke_and_soft_delete_reopen_clears_permissions(
            new_tidb_store_with_prefix(&db, "c10").await,
        )
        .await;
        cases_09_12::case_11_three_tier_erasure_and_reregistration(
            new_tidb_store_with_prefix(&db, "c11").await,
        )
        .await;
        cases_09_12::case_12_multi_realm_isolation_and_emergency_ops(
            new_tidb_store_with_prefix(&db, "c12").await,
        )
        .await;
        cases_13_14::case_13_settings_runtime_policy_overrides(
            new_tidb_store_with_prefix(&db, "c13").await,
        )
        .await;
        cases_13_14::case_14_oauth_login_csrf_and_session_ticket(
            new_tidb_store_with_prefix(&db, "c14").await,
        )
        .await;
        cases_15_16::case_15_passkey_totp_apikey_security_guards(
            new_tidb_store_with_prefix(&db, "c15").await,
        )
        .await;
        cases_15_16::case_16_tenancy_impersonation_and_merge_cycle(
            new_tidb_store_with_prefix(&db, "c16").await,
        )
        .await;
    };
    let res = futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(run)).await;
    let _ = db.close().await;
    let _ = admin
        .execute_raw(Statement::from_string(
            DbBackend::MySql,
            format!("DROP DATABASE IF EXISTS `{db_name}`"),
        ))
        .await;
    let _ = admin.close().await;
    if let Err(payload) = res {
        std::panic::resume_unwind(payload);
    }
}
