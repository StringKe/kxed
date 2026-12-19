use super::{refresh, SettingsPlugin};
use crate::settings::flags::handle::DeclaredFeature;
use crate::settings::flags::store::{
    FeatureFlagStore, FeatureOverrideRow, FeatureStoreFuture, SqlFeatureFlagStore,
};
use crate::settings::flags::{FeatureMeta, FeatureRollout, FeatureSnapshot, Features};
use crate::settings::groups::handle::Groups;
use crate::settings::groups::store::{
    SettingsRow, SettingsStore, SettingsStoreFuture, SqlSettingsStore,
};
use crate::settings::groups::{SettingsError, SettingsGroup};
use crate::settings::tables::SettingsTables;
use kxed_core::plugin::PluginStopSignal;
use kxed_core::testing::{pin_callsite_interest, EVENT_LIMIT};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

#[derive(Default)]
struct Messages(Mutex<Vec<String>>);

impl Messages {
    fn drain(&self) -> Vec<String> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

struct Collect(Vec<String>);

impl Visit for Collect {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0
                .push(format!("{value:?}").trim_matches('"').to_owned());
        }
    }
}

struct Recording(Arc<Messages>);

impl Subscriber for Recording {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut collect = Collect(Vec::new());
        event.record(&mut collect);
        self.0 .0.lock().unwrap().extend(collect.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 黑洞里的连接让重读一直不返回；stop 之后循环立即结束，不等这次重读。
#[tokio::test]
async fn a_reload_that_never_returns_ends_with_the_stop() {
    let entered = Arc::new(Notify::new());
    let reloading = entered.clone();
    let reload = move || {
        reloading.notify_one();
        std::future::pending()
    };
    let (signal, stop) = PluginStopSignal::new();
    let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
    tokio::time::timeout(EVENT_LIMIT, entered.notified())
        .await
        .expect("the loop starts a reload");
    signal.cancel();
    let ended = tokio::time::timeout(EVENT_LIMIT, looping).await;
    assert!(matches!(ended, Ok(Ok(Ok(())))), "{ended:?}");
}

/// 重读失败只在首次失败与恢复时各写一条日志，中间连续失败保持静默。
#[tokio::test]
async fn a_run_of_failures_logs_once_and_a_recovery_clears_it() {
    pin_callsite_interest();
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = attempts.clone();
    let reload = move || {
        let outcome = seen.fetch_add(1, Ordering::SeqCst);
        async move {
            if outcome < 3 {
                Err("unavailable".to_owned())
            } else {
                Ok(())
            }
        }
    };
    let (signal, stop) = PluginStopSignal::new();
    let messages = Arc::new(Messages::default());
    let observed = messages.clone();
    let guard = tracing::subscriber::set_default(Recording(observed));
    let looping = tokio::spawn(refresh(reload, Duration::from_millis(1), stop));
    let settled = tokio::time::timeout(EVENT_LIMIT, async {
        while attempts.load(Ordering::SeqCst) < 4 {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    })
    .await;
    assert!(settled.is_ok(), "the loop keeps reloading after a recovery");
    signal.cancel();
    assert!(matches!(
        tokio::time::timeout(EVENT_LIMIT, looping).await,
        Ok(Ok(Ok(())))
    ));
    drop(guard);
    let seen = messages.drain();
    assert_eq!(seen.len(), 2, "{seen:?}");
    assert!(seen[0].contains("could not be reloaded"), "{seen:?}");
    assert!(seen[1].contains("readable again"), "{seen:?}");
}

#[test]
fn migrations_is_consolidated_into_a_single_clean_migration() {
    let default_migs = SettingsPlugin::migrations();
    assert_eq!(default_migs.len(), 2);
    assert_eq!(default_migs[0].name(), "m20261023_000001_kxed_settings");
    assert_eq!(
        default_migs[1].name(),
        "m20261220_000002_kxed_settings_comments"
    );

    let custom = SettingsTables::with_prefix("acme").unwrap();
    let custom_migs = SettingsPlugin::migrations_with(custom);
    assert_eq!(custom_migs.len(), 2);
    assert_eq!(custom_migs[0].name(), "m20261023_000001_acme_settings");
    assert_eq!(
        custom_migs[1].name(),
        "m20261220_000002_acme_settings_comments"
    );
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct CustomGroup {
    retries: u32,
}

impl SettingsGroup for CustomGroup {
    const NAME: &'static str = "custom_group";
    const LABEL: &'static str = "Custom";
    const FIELDS: &'static [crate::settings::SettingsField] = &[];
}

#[derive(Default)]
struct MemorySettingsStore {
    rows: Mutex<HashMap<String, (String, i64)>>,
}

impl SettingsStore for MemorySettingsStore {
    fn load(&self) -> SettingsStoreFuture<'_, Result<Vec<SettingsRow>, SettingsError>> {
        let rows = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .map(|(name, (payload, version))| SettingsRow {
                name: name.clone(),
                payload: payload.clone(),
                version: *version,
            })
            .collect();
        Box::pin(async move { Ok(rows) })
    }

    fn save(
        &self,
        name: &str,
        payload: String,
        expected: i64,
        _changed: Vec<String>,
    ) -> SettingsStoreFuture<'_, Result<i64, SettingsError>> {
        let mut guard = self.rows.lock().unwrap();
        let current = guard.get(name).map(|(_, v)| *v).unwrap_or(0);
        if current != expected {
            let conflict = name.to_owned();
            return Box::pin(async move { Err(SettingsError::VersionConflict(conflict)) });
        }
        let next = expected + 1;
        guard.insert(name.to_owned(), (payload, next));
        Box::pin(async move { Ok(next) })
    }
}

#[derive(Default)]
struct MemoryFeatureStore {
    rows: Mutex<HashMap<(String, String), bool>>,
}

impl FeatureFlagStore for MemoryFeatureStore {
    fn load(
        &self,
    ) -> FeatureStoreFuture<'_, Result<Vec<FeatureOverrideRow>, crate::settings::FeaturesError>>
    {
        let rows = self
            .rows
            .lock()
            .unwrap()
            .iter()
            .map(|((feature, scope), active)| FeatureOverrideRow {
                feature: feature.clone(),
                scope: scope.clone(),
                active: *active,
            })
            .collect();
        Box::pin(async move { Ok(rows) })
    }

    fn write(
        &self,
        feature: &str,
        scope: &str,
        active: bool,
    ) -> FeatureStoreFuture<'_, Result<(), crate::settings::FeaturesError>> {
        self.rows
            .lock()
            .unwrap()
            .insert((feature.to_owned(), scope.to_owned()), active);
        Box::pin(async { Ok(()) })
    }

    fn remove(
        &self,
        feature: &str,
        scope: &str,
    ) -> FeatureStoreFuture<'_, Result<bool, crate::settings::FeaturesError>> {
        let removed = self
            .rows
            .lock()
            .unwrap()
            .remove(&(feature.to_owned(), scope.to_owned()))
            .is_some();
        Box::pin(async move { Ok(removed) })
    }
}

#[tokio::test]
async fn custom_settings_and_feature_stores_work_end_to_end() {
    let settings_store = Arc::new(MemorySettingsStore::default());
    let feature_store = Arc::new(MemoryFeatureStore::default());

    let plugin = SettingsPlugin::new()
        .with_settings_store(settings_store.clone())
        .with_feature_store(feature_store.clone())
        .with_feature("beta", FeatureRollout::none());
    assert!(!plugin.uses_sql_store());

    let groups = Groups::new(settings_store);
    let (initial, v0) = groups.read::<CustomGroup>().await.unwrap();
    assert_eq!(initial, CustomGroup { retries: 0 });
    assert_eq!(v0, 0);

    let v1 = groups
        .save::<CustomGroup>(serde_json::json!({"retries": 5}), 0)
        .await
        .unwrap();
    assert_eq!(v1, 1);
    let (loaded, v_loaded) = groups.read::<CustomGroup>().await.unwrap();
    assert_eq!(loaded, CustomGroup { retries: 5 });
    assert_eq!(v_loaded, 1);

    let declared = HashMap::from([(
        Arc::from("beta"),
        DeclaredFeature {
            rollout: FeatureRollout::none(),
            meta: FeatureMeta::default(),
        },
    )]);
    let features = Features::new(declared, feature_store, FeatureSnapshot::default());
    assert!(!features.is_active("beta", "user:1").await.unwrap());
    features.enable("beta", Some("user:1")).await.unwrap();
    assert!(features.is_active("beta", "user:1").await.unwrap());
    assert!(features.reset("beta", Some("user:1")).await.unwrap());
    assert!(!features.is_active("beta", "user:1").await.unwrap());
}

#[cfg(feature = "seaorm-sqlite")]
#[tokio::test]
async fn sql_stores_and_single_migration_work_with_custom_table_prefix() {
    use crate::seaorm::audit::history::{history_migrations_with, records_with, AuditTables};
    use crate::seaorm::sea_orm::Database;
    use crate::seaorm::sea_orm_migration::SchemaManager;

    let db = Arc::new(Database::connect("sqlite::memory:").await.unwrap());
    let tables = SettingsTables::with_prefix("tenant_a").unwrap();
    let audit_tables = AuditTables::with_prefix("tenant_a").unwrap();
    let plugin = SettingsPlugin::new()
        .with_table_prefix("tenant_a")
        .unwrap()
        .with_audit_table_prefix("tenant_a")
        .unwrap()
        .with_audit_log();
    assert_eq!(plugin.tables(), &tables);

    let manager = SchemaManager::new(&*db);
    for mig in history_migrations_with(audit_tables.clone()) {
        mig.up(&manager).await.unwrap();
    }
    for mig in SettingsPlugin::migrations_with(tables.clone()) {
        mig.up(&manager).await.unwrap();
    }

    let settings_store = Arc::new(
        SqlSettingsStore::new(db.clone(), tables.clone())
            .with_audit_log(true)
            .with_audit_tables(audit_tables.clone()),
    );
    let groups = Groups::new(settings_store);
    let v1 = groups
        .save::<CustomGroup>(serde_json::json!({"retries": 9}), 0)
        .await
        .unwrap();
    assert_eq!(v1, 1);
    let (loaded, v_loaded) = groups.read::<CustomGroup>().await.unwrap();
    assert_eq!(loaded.retries, 9);
    assert_eq!(v_loaded, 1);

    let feature_store = Arc::new(
        SqlFeatureFlagStore::new(db.clone(), tables.clone())
            .with_audit_log(true)
            .with_audit_tables(audit_tables.clone()),
    );
    let declared = HashMap::from([(
        Arc::from("rollout-x"),
        DeclaredFeature {
            rollout: FeatureRollout::none(),
            meta: FeatureMeta::default(),
        },
    )]);
    let features = Features::new(declared, feature_store, FeatureSnapshot::default());
    features.enable("rollout-x", None).await.unwrap();
    assert!(features.is_active("rollout-x", "user:9").await.unwrap());
    assert!(features.reset("rollout-x", None).await.unwrap());

    // 审计记录写入自定义前缀审计表，且 entity 为自定义表名
    let settings_audit = records_with(&*db, &audit_tables, "tenant_a_settings")
        .await
        .unwrap();
    assert_eq!(settings_audit.len(), 1);
    let features_audit = records_with(&*db, &audit_tables, "tenant_a_features")
        .await
        .unwrap();
    assert_eq!(features_audit.len(), 2);

    // down 清理全部 3 张自定义表
    for mig in SettingsPlugin::migrations_with(tables) {
        mig.down(&manager).await.unwrap();
    }
}
