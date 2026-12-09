use crate::cache::{Cache, CacheLocality, CachePlugin, CacheScope};
use crate::seaorm::SeaOrmPlugin;
use kxed_core::testing::PluginHarness;

#[tokio::test]
async fn cache_plugin_boots_with_sql_and_database_backends() {
    let missing = PluginHarness::new()
        .config_override("cache.backend", "sql")
        .plugin(CachePlugin::new())
        .boot()
        .await
        .err()
        .expect("sql backend without SeaOrmPlugin must fail");
    assert!(missing.is_configuration(), "{missing}");

    let temp_dir = tempfile::tempdir().unwrap();
    let db_path = temp_dir.path().join("cache.sqlite");
    let file_url = format!("sqlite://{}?mode=rwc", db_path.display());

    let mut running = PluginHarness::new()
        .config_override("database.url", file_url)
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    let scope = running.require_state::<CacheScope>().unwrap();
    assert_eq!(scope.locality(), CacheLocality::Shared);
    let cache = running.require_state::<Cache>().unwrap();
    cache.insert("plugin_key", &b"ok"[..]).await.unwrap();
    assert_eq!(
        cache.get("plugin_key").await.unwrap().as_deref(),
        Some(&b"ok"[..])
    );
    running.shutdown().await.unwrap();

    let mut mem = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "database")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .boot()
        .await
        .unwrap();
    assert_eq!(
        mem.require_state::<CacheScope>().unwrap().locality(),
        CacheLocality::ProcessLocal
    );
    mem.shutdown().await.unwrap();
}

#[cfg(feature = "auth-otp")]
#[tokio::test]
async fn otp_plugin_works_end_to_end_with_sql_cache() {
    use crate::auth::otp::{OtpIssueOptions, OtpPlugin, OtpService};

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(OtpPlugin::new())
        .boot()
        .await
        .unwrap();
    let otp = running.require_state::<OtpService>().unwrap();
    let issued = otp
        .issue("login", "user:sql", OtpIssueOptions::new())
        .await
        .unwrap();
    otp.verify("login", "user:sql", &issued.code).await.unwrap();
    running.shutdown().await.unwrap();
}

#[cfg(feature = "session-lease")]
#[tokio::test]
async fn device_lease_plugin_works_end_to_end_with_sql_cache() {
    use crate::session::lease::{DeviceLease, DeviceLeaseError, DeviceLeasePlugin};
    use kxed_core::Uid;
    use std::time::Duration;

    let mut running = PluginHarness::new()
        .config_override("database.url", "sqlite::memory:")
        .config_override("cache.backend", "sql")
        .plugin(SeaOrmPlugin::new())
        .plugin(CachePlugin::new())
        .plugin(DeviceLeasePlugin::new())
        .boot()
        .await
        .unwrap();
    let lease_svc = running.require_state::<DeviceLease>().unwrap();
    let uid = Uid::from("u_sql_1");
    let lease = lease_svc
        .acquire(&uid, "dev-a", Duration::from_secs(30))
        .await
        .unwrap();
    assert!(matches!(
        lease_svc
            .acquire(&uid, "dev-b", Duration::from_secs(30))
            .await,
        Err(DeviceLeaseError::Taken { .. })
    ));
    lease_svc
        .renew(&lease, Duration::from_secs(60))
        .await
        .unwrap();
    let taken = lease_svc
        .takeover(&uid, "dev-b", Duration::from_secs(30))
        .await
        .unwrap();
    assert_eq!(
        lease_svc.holder(&uid).await.unwrap().as_deref(),
        Some("dev-b")
    );
    assert!(matches!(
        lease_svc.renew(&lease, Duration::from_secs(30)).await,
        Err(DeviceLeaseError::Lost)
    ));
    assert_eq!(taken.device(), "dev-b");
    running.shutdown().await.unwrap();
}
