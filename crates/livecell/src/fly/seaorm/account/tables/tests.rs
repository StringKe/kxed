use super::*;

#[test]
fn account_tables_validates_identifiers_and_uniqueness() {
    let prefixed = AccountTables::with_prefix("app").unwrap();
    assert_eq!(prefixed.users, "app_users");
    assert_eq!(prefixed.tenants, "app_tenants");
    assert_eq!(prefixed.memberships, "app_memberships");
    assert_eq!(prefixed.login_limits, "app_login_limits");
    assert_eq!(prefixed.recovery_codes, "app_recovery_codes");

    let trailing = AccountTables::with_prefix("app_").unwrap();
    assert_eq!(trailing, prefixed);

    assert!(matches!(
        AccountTables::with_prefix(""),
        Err(AccountTablesError::EmptyPrefix)
    ));
    assert!(matches!(
        AccountTables::with_prefix("1bad"),
        Err(AccountTablesError::InvalidIdentifier { field: "users", .. })
    ));
    assert!(matches!(
        AccountTables::with_prefix("bad-name"),
        Err(AccountTablesError::InvalidIdentifier { field: "users", .. })
    ));
    assert!(matches!(
        AccountTables::new("a", "b", "c", "d", "a"),
        Err(AccountTablesError::DuplicateTableName { name }) if name == "a"
    ));
    let long = "a".repeat(64);
    assert!(matches!(
        AccountTables::new(long, "b", "c", "d", "e"),
        Err(AccountTablesError::InvalidIdentifier { field: "users", .. })
    ));
}

#[test]
fn bounded_index_names_stay_within_63_bytes() {
    let long_table = "a".repeat(63);
    let idx = bounded_index_name(&long_table, "username_bytes");
    assert!(idx.len() <= MAX_SQL_IDENTIFIER_LEN, "{idx}");
    assert!(is_valid_sql_identifier(&idx), "{idx}");
}

#[test]
fn account_models_redact_sensitive_fields_in_debug() {
    let u = UserRow {
        id: 1,
        username: "admin".to_owned(),
        display_name: "Admin".to_owned(),
        password_hash: "argon2id-secret-hash".to_owned(),
        stamp: "security-stamp-secret".to_owned(),
        disabled: false,
        must_change_password: false,
        challenge_failures: 0,
        challenge_window: 0,
        totp_secret: Some("totp-secret-value".to_owned()),
        totp_pending: Some("totp-pending-value".to_owned()),
        totp_pending_expires: 0,
        totp_last_step: 0,
    };
    let rendered = format!("{u:?}");
    assert!(rendered.contains("admin"), "{rendered}");
    assert!(!rendered.contains("argon2id-secret-hash"), "{rendered}");
    assert!(!rendered.contains("security-stamp-secret"), "{rendered}");
    assert!(!rendered.contains("totp-secret-value"), "{rendered}");
    assert!(!rendered.contains("totp-pending-value"), "{rendered}");

    let rc = RecoveryCodeRow {
        id: 1,
        user_id: 1,
        salt: "salt-secret".to_owned(),
        code_hash: "code-hash-secret".to_owned(),
        pending: false,
    };
    let rc_rendered = format!("{rc:?}");
    assert!(!rc_rendered.contains("salt-secret"), "{rc_rendered}");
    assert!(!rc_rendered.contains("code-hash-secret"), "{rc_rendered}");
}
