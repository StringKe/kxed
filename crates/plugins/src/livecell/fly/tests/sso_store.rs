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
    assert!(FlySsoConfig::enabled()
        .with_stateless(true)
        .validate()
        .is_err());
    assert!(FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_key(SecretString::from(base64::Engine::encode(
            &base64::engine::general_purpose::STANDARD,
            [7u8; 32]
        ),))
        .with_stateless_ttl(std::time::Duration::ZERO)
        .validate()
        .is_err());
}

#[test]
fn sso_diagnostics_and_redis_builder_preflight() {
    use crate::livecell::fly::sso::diagnose_topology;
    use crate::session::SessionBackendKind;

    let key = SecretString::from(base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        [55u8; 32],
    ));
    let db_sso = FlySsoConfig::enabled().with_cookie_name("kxed_sso");
    let warning = diagnose_topology(&db_sso, false, SessionBackendKind::Database)
        .expect("db-only SSO must emit diagnostic");
    assert!(warning.contains("stateless") && warning.contains("redis"));
    assert!(diagnose_topology(&db_sso, true, SessionBackendKind::Cookie).is_none());
    assert!(diagnose_topology(&db_sso, false, SessionBackendKind::Redis).is_none());
    let stateless_sso = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_key(key);
    assert!(diagnose_topology(&stateless_sso, false, SessionBackendKind::Database).is_none());

    #[cfg(all(feature = "livecell-fly-seaorm", feature = "auth-redis"))]
    {
        use super::seaorm::TOTP_KEY;
        use crate::livecell::FlyAccountPlugin;
        use crate::seaorm::SeaOrmPlugin;
        use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};
        use kxed_core::ConfigLoader;

        let bytes: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(13));
        let app_key = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes);
        let cfg = ConfigLoader::testing()
            .with_override("fly.accounts.totp_key", TOTP_KEY)
            .unwrap()
            .with_override("session.backend", "cookie")
            .unwrap()
            .with_override("app.key", app_key)
            .unwrap()
            .load()
            .unwrap();
        let probe = ProcessLocalProbe::new(cfg, vec![PluginId::of::<SeaOrmPlugin>()]);
        let err = FlyAccountPlugin::seaorm("/account", "/admin")
            .unwrap()
            .with_redis_sessions()
            .check_config(&probe)
            .unwrap_err()
            .to_string();
        assert!(err.contains("redis"), "{err}");
    }
}
