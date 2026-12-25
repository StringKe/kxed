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
    assert!(
        FlySsoConfig::enabled()
            .with_cookie_name("bad name")
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_cookie_domain("..example.com")
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_cookie_domain(".example.com")
            .validate()
            .is_ok()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_login_url("javascript:alert(1)")
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_login_url("//evil.com/login")
            .validate()
            .is_err()
    );
    for ok_url in [
        "http://{host}:18000/account/login",
        "https://{host}/account/login",
        "{scheme}://{host}:18000/account/login",
        "{scheme}://hub.example.com/account/login?from=spoke",
    ] {
        assert!(
            FlySsoConfig::enabled()
                .with_login_url(ok_url)
                .validate()
                .is_ok(),
            "expected valid login_url: {ok_url}"
        );
    }
    for bad_url in [
        "http://{host}.evil.com/account/login",
        "http://{unknown}:18000/account/login",
        "http://hub.example.com/{host}",
        "http://user@{host}:18000/account/login",
        "/{host}/login",
        "http://{host}:notaport/account/login",
    ] {
        assert!(
            FlySsoConfig::enabled()
                .with_login_url(bad_url)
                .validate()
                .is_err(),
            "expected invalid login_url: {bad_url}"
        );
    }
    assert!(
        FlySsoConfig::enabled()
            .with_allowed_redirect_hosts([
                "127.0.0.1",
                "192.168.22.206",
                "::1",
                "[::1]",
                "*.corp.local",
                "private",
                "192.168.0.0/16",
                "10.0.0.0/8",
                "172.16.0.0/12",
                "100.64.0.0/10",
                "fc00::/7",
            ])
            .validate()
            .is_ok()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_allowed_redirect_hosts(["192.168.0.0/33"])
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_allowed_redirect_hosts(["https://a.com"])
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_allowed_redirect_hosts(["[::1]:18000"])
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_shared_key(SecretString::from("short"))
            .validate()
            .is_err()
    );
    assert!(
        FlySsoConfig::enabled()
            .with_stateless(true)
            .validate()
            .is_err()
    );
    let valid_64b_key = SecretString::from(base64::Engine::encode(
        &base64::engine::general_purpose::STANDARD,
        std::array::from_fn::<u8, 64, _>(|i| (i as u8).wrapping_mul(37).wrapping_add(13)),
    ));
    let ttl_err = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_key(valid_64b_key)
        .with_stateless_ttl(std::time::Duration::ZERO)
        .validate()
        .unwrap_err()
        .to_string();
    assert!(ttl_err.contains("stateless_ttl_secs"), "{ttl_err}");
}

#[test]
fn sso_shared_key_requires_at_least_64_bytes_base64() {
    use crate::livecell::fly::sso_stateless::StatelessSsoRuntime;
    use kxed_core::GuardName;
    use std::time::Duration;

    let encode = |len: usize| {
        let bytes: Vec<u8> = (0..len)
            .map(|i| (i as u8).wrapping_mul(37).wrapping_add(13))
            .collect();
        base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes)
    };

    let missing_err = FlySsoConfig::enabled()
        .with_stateless(true)
        .validate()
        .unwrap_err()
        .to_string();
    assert!(missing_err.contains("at least 64 bytes"), "{missing_err}");
    assert!(!missing_err.contains("32 bytes"), "{missing_err}");

    for len in [32usize, 48usize] {
        let key = SecretString::from(encode(len));
        let sso = FlySsoConfig::enabled()
            .with_stateless(true)
            .with_shared_key(key);
        let config_err = sso.validate().unwrap_err().to_string();
        assert!(
            config_err.contains("at least 64 bytes"),
            "len={len}: {config_err}"
        );
        assert!(!config_err.contains("32 bytes"), "len={len}: {config_err}");

        let runtime_err = StatelessSsoRuntime::from_config(
            &sso,
            GuardName::new("web").unwrap(),
            false,
            Duration::from_secs(3600),
        )
        .err()
        .expect("short key must be rejected");
        assert!(
            runtime_err.contains("at least 64 bytes"),
            "len={len}: {runtime_err}"
        );
        assert!(
            !runtime_err.contains("32 bytes"),
            "len={len}: {runtime_err}"
        );
    }

    let raw_64 = encode(64);
    for formatted in [raw_64.clone(), format!("base64:{raw_64}")] {
        let sso = FlySsoConfig::enabled()
            .with_stateless(true)
            .with_shared_key(SecretString::from(formatted));
        sso.validate()
            .expect("64-byte base64 key must pass validate");
        StatelessSsoRuntime::from_config(
            &sso,
            GuardName::new("web").unwrap(),
            false,
            Duration::from_secs(3600),
        )
        .expect("64-byte base64 key must pass StatelessSsoRuntime::from_config");
    }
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
        use kxed_core::ConfigLoader;
        use kxed_core::plugin::{Plugin, PluginId, ProcessLocalProbe};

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
        let (session, auth, fly) =
            FlyAccountPlugin::seaorm("/account", "/admin", super::seaorm::tables())
                .unwrap()
                .with_redis_sessions()
                .into_plugins();
        let err = session
            .check_config(&probe)
            .and_then(|()| auth.check_config(&probe))
            .and_then(|()| fly.check_config(&probe))
            .unwrap_err()
            .to_string();
        assert!(err.contains("redis"), "{err}");
    }
}
