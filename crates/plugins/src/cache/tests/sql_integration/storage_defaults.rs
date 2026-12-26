use super::*;
use crate::cache::CacheTables;
use crate::seaorm::{AppCtxDatabase, MigrationLock};
use kxed_core::database::AppStorageDefaults;
use sea_orm_migration::SchemaManager;

#[tokio::test]
async fn app_storage_defaults_and_table_prefix_precedence_apply_to_cache() {
    type PrefixCase<'a> = (
        &'a str,
        Option<&'a str>,
        Option<&'a str>,
        Option<CacheTables>,
        &'a str,
    );
    let cases: [PrefixCase<'_>; 4] = [
        ("default", None, None, None, "kxed_cache_entries"),
        ("app_defaults", Some("org"), None, None, "org_cache_entries"),
        (
            "plugin_prefix_overrides_defaults",
            Some("org"),
            Some("own"),
            None,
            "own_cache_entries",
        ),
        (
            "explicit_tables_override_prefix",
            Some("org"),
            Some("own"),
            Some(CacheTables::new("t_e", "t_l", "t_m", "t_s").unwrap()),
            "t_e",
        ),
    ];

    for (label, global_prefix, plugin_prefix, explicit_tables, expected_entries) in cases {
        let mut harness = PluginHarness::new()
            .config_override("database.url", "sqlite::memory:")
            .config_override("cache.backend", "sql")
            .plugin(SeaOrmPlugin::new().with_auto_migrate(MigrationLock::new("cache_defaults")));
        if let Some(prefix) = global_prefix {
            harness = harness.state(AppStorageDefaults::new().with_table_prefix(prefix).unwrap());
        }
        let mut plugin = CachePlugin::new();
        if let Some(prefix) = plugin_prefix {
            plugin = plugin.with_table_prefix(prefix);
        }
        if let Some(tables) = explicit_tables {
            plugin = plugin.with_tables(tables);
        }
        let mut running = harness.plugin(plugin).boot().await.unwrap();
        let db = running.app().db().unwrap();
        let schema = SchemaManager::new(&*db);
        let cache = running.require_state::<Cache>().unwrap();
        cache.insert("audit", &b"ok"[..]).await.unwrap();
        assert_eq!(
            cache.get("audit").await.unwrap().as_deref(),
            Some(&b"ok"[..])
        );

        let candidates = [
            "kxed_cache_entries",
            "org_cache_entries",
            "orgcache_entries",
            "own_cache_entries",
            "owncache_entries",
            "t_e",
        ];
        let mut existing = Vec::new();
        for name in candidates {
            if schema.has_table(name).await.unwrap() {
                existing.push(name);
            }
        }
        assert_eq!(existing, vec![expected_entries], "case={label}");
        running.shutdown().await.unwrap();
    }
}

#[cfg(all(
    feature = "settings",
    feature = "notify",
    feature = "domain-events-sql",
    feature = "rollups"
))]
#[test]
fn all_sql_table_builders_normalize_prefix_consistently() {
    for raw in ["igaming", "igaming_"] {
        assert_eq!(
            crate::cache::CacheTables::with_prefix(raw).unwrap().entries,
            "igaming_cache_entries"
        );
        assert_eq!(
            crate::settings::SettingsTables::with_prefix(raw)
                .unwrap()
                .settings,
            "igaming_settings"
        );
        assert_eq!(
            crate::domain_events::DomainEventTables::with_prefix(raw)
                .unwrap()
                .outbox,
            "igaming_domain_outbox"
        );
        assert_eq!(
            crate::notify::NotifyTables::with_prefix(raw)
                .unwrap()
                .notifications,
            "igaming_notifications"
        );
        assert_eq!(
            crate::rollups::RollupTables::with_prefix(raw)
                .unwrap()
                .windows,
            "igaming_rollup_windows"
        );
    }

    assert!(crate::cache::CacheTables::with_prefix("").is_err());
    assert!(crate::settings::SettingsTables::with_prefix("").is_err());
    assert!(crate::domain_events::DomainEventTables::with_prefix("").is_err());
    assert!(crate::notify::NotifyTables::with_prefix("").is_err());
    assert!(crate::rollups::RollupTables::with_prefix("").is_err());
}
