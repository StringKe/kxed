use crate::livecell::FlySsoConfig;
use kxed_core::SecretString;

#[cfg(all(feature = "livecell-fly-seaorm", feature = "seaorm-sqlite"))]
#[tokio::test]
async fn sql_session_namespace_shares_or_isolates_records() {
    use crate::session::{
        LoadedRecord, SessionBackend, SessionClass, SessionKey, SqlSessionStore, StoredRecord,
    };
    use sea_orm::Database;
    use tower_sessions::session::Id;

    let file = tempfile::NamedTempFile::new().unwrap();
    let url = format!("sqlite://{}?mode=rwc", file.path().display());
    let database = Database::connect(url).await.unwrap();
    SqlSessionStore::migrate(&database).await.unwrap();
    let store = |ns: &str| {
        let database = database.clone();
        let ns = ns.to_owned();
        async move {
            SqlSessionStore::new(database)
                .await
                .unwrap()
                .with_namespace(ns)
        }
    };
    let (hub, mini, other) = (
        store("corp_sso").await,
        store("corp_sso").await,
        store("other_ns").await,
    );
    let key = SessionKey::of(&Id::default());
    let record = StoredRecord {
        bytes: br#"{"user":"alice"}"#.to_vec(),
        expiry: time::OffsetDateTime::now_utc() + time::Duration::hours(1),
        class: SessionClass::Authenticated,
    };
    assert!(hub.create(key, &record).await.unwrap());
    assert!(matches!(
        mini.load(key, 4096).await.unwrap(),
        LoadedRecord::Encoded(_)
    ));
    assert!(matches!(
        other.load(key, 4096).await.unwrap(),
        LoadedRecord::Missing
    ));
}

#[test]
fn sso_config_validation_rejects_invalid_inputs() {
    assert!(FlySsoConfig::default().validate().is_ok());
    assert!(FlySsoConfig::enabled()
        .with_cookie_name("bad name")
        .validate()
        .is_err());
    assert!(FlySsoConfig::enabled()
        .with_cookie_domain("..example.com")
        .validate()
        .is_err());
    assert!(FlySsoConfig::enabled()
        .with_cookie_domain(".example.com")
        .validate()
        .is_ok());
    assert!(FlySsoConfig::enabled()
        .with_login_url("javascript:alert(1)")
        .validate()
        .is_err());
    assert!(FlySsoConfig::enabled()
        .with_login_url("//evil.com/login")
        .validate()
        .is_err());
    assert!(FlySsoConfig::enabled()
        .with_allowed_redirect_hosts(["https://a.com"])
        .validate()
        .is_err());
    assert!(FlySsoConfig::enabled()
        .with_shared_key(SecretString::from("short"))
        .validate()
        .is_err());
}
