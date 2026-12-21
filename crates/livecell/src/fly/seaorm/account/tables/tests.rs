use super::*;

#[test]
fn account_tables_validates_identifiers_uniqueness_and_prefix() {
    let prefixed = AccountTables::with_prefix("app").unwrap();
    assert_eq!(prefixed.users, "app_users");
    assert_eq!(prefixed.tenants, "app_tenants");
    assert_eq!(prefixed.memberships, "app_memberships");
    assert_eq!(prefixed.login_limits, "app_login_limits");
    assert_eq!(prefixed.recovery_codes, "app_recovery_codes");
    assert_eq!(prefixed.table_prefix(), "app");

    let trailing = AccountTables::with_prefix("app_").unwrap();
    assert_eq!(trailing, prefixed);
    assert_eq!(trailing.table_prefix(), "app");

    let custom = AccountTables::new("staff", "t", "m", "l", "r").unwrap();
    assert_eq!(custom.table_prefix(), "staff");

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
