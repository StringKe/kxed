use crate::settings::groups::handle::Groups;
use crate::settings::groups::store::{SettingsRow, SettingsStore, SettingsStoreFuture};
use crate::settings::groups::{SettingsError, SettingsField, SettingsGroup};
use kxed_core::{AppErr, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct MemoryStore {
    rows: Mutex<HashMap<String, (String, i64)>>,
}

impl SettingsStore for MemoryStore {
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

#[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
struct AddOnly {
    daily: u32,
    legacy: u32,
    monthly: u32,
}

#[derive(Serialize, Deserialize, Default, Debug)]
struct ReportsRaw {
    limits: Value,
}

macro_rules! impl_reports_group {
    ($ty:ty) => {
        impl SettingsGroup for $ty {
            const NAME: &'static str = "reports";
            const LABEL: &'static str = "Reports";
            const FIELDS: &'static [SettingsField] = &[];
        }
    };
}

impl_reports_group!(ReportsRaw);

async fn save_group<T: SettingsGroup>(
    groups: &Groups,
    value: &T,
    version: i64,
) -> Result<i64, SettingsError> {
    let encoded = serde_json::to_value(value).unwrap();
    groups.save::<T>(encoded, version).await
}

#[tokio::test]
async fn multiple_unreadable_nested_keys_are_all_reported_in_order() {
    #[derive(Serialize, Deserialize, Default)]
    struct TwoNested {
        enabled: bool,
        quota: AddOnly,
        limits: AddOnly,
    }
    impl_reports_group!(TwoNested);

    let store = Arc::new(MemoryStore::default());
    let groups = Groups::new(store.clone());
    let v1 = groups
        .save::<ReportsRaw>(
            json!({
                "enabled": false,
                "quota": { "daily": 10, "legacy": 1 },
                "limits": { "daily": 50, "legacy": 9 },
                "legacy_top": 33,
            }),
            0,
        )
        .await
        .unwrap();
    assert_eq!(v1, 1);

    let (mut next, ver) = groups.read::<TwoNested>().await.unwrap();
    assert_eq!(ver, 1);
    assert_eq!(next.limits.daily, 0);
    assert_eq!(next.quota.daily, 0);
    next.enabled = true;

    let err = save_group(&groups, &next, ver).await.unwrap_err();
    assert_eq!(
        err,
        SettingsError::NestedDecodeFailed {
            group: "reports".to_owned(),
            fields: vec!["limits".to_owned(), "quota".to_owned()],
        }
    );
    let app_err = AppErr::from(err);
    assert_eq!(app_err.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(app_err.code(), Some("settings_nested_decode_failed"));
    assert!(app_err.to_string().contains("limits"), "{app_err}");
    assert!(app_err.to_string().contains("quota"), "{app_err}");

    let (raw, raw_ver) = groups.read::<ReportsRaw>().await.unwrap();
    assert_eq!(raw_ver, 1);
    assert_eq!(raw.limits["daily"], 50);
    assert_eq!(raw.limits["legacy"], 9);
}

#[tokio::test]
async fn unknown_top_level_object_is_preserved_and_scalar_mismatch_still_saves() {
    #[derive(Serialize, Deserialize, Default)]
    struct ScalarGroup {
        trial_days: u32,
        enabled: bool,
    }
    impl_reports_group!(ScalarGroup);

    let store = Arc::new(MemoryStore::default());
    let groups = Groups::new(store.clone());
    let v1 = groups
        .save::<ReportsRaw>(
            json!({
                "trial_days": "seven",
                "enabled": false,
                "legacy_obj": { "keep": 42 },
            }),
            0,
        )
        .await
        .unwrap();
    assert_eq!(v1, 1);

    let (mut next, ver) = groups.read::<ScalarGroup>().await.unwrap();
    assert_eq!(ver, 1);
    assert_eq!(next.trial_days, 0);
    next.trial_days = 8;
    next.enabled = true;

    let v2 = save_group(&groups, &next, ver).await.unwrap();
    assert_eq!(v2, 2);

    let rows = store.load().await.unwrap();
    let stored: Value = serde_json::from_str(&rows[0].payload).unwrap();
    assert_eq!(stored["trial_days"], 8);
    assert_eq!(stored["enabled"], true);
    assert_eq!(stored["legacy_obj"]["keep"], 42);
}

#[cfg(feature = "seaorm-sqlite")]
mod sqlite_restart_evolution {
    use super::*;
    use crate::seaorm::sea_orm::Database;
    use crate::seaorm::sea_orm_migration::SchemaManager;
    use crate::settings::SettingsPlugin;
    use crate::settings::groups::store::SqlSettingsStore;
    use crate::settings::tables::SettingsTables;
    use kxed_core::testing::pin_callsite_interest;
    use tracing::field::{Field, Visit};
    use tracing::span::{Attributes, Id, Record};
    use tracing::{Event, Metadata, Subscriber};

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct LimitOld {
        daily: u32,
        legacy: u32,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    #[serde(default)]
    struct AddDefault {
        daily: u32,
        legacy: u32,
        monthly: u32,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct LimitNew {
        daily: u32,
        monthly: u32,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    #[serde(default)]
    struct LimitCompat {
        daily: u32,
        monthly: u32,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct ReportsOld {
        enabled: bool,
        limits: LimitOld,
        legacy_top: u32,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct ReportsOnlyAdd {
        enabled: bool,
        limits: AddOnly,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct ReportsAddWithDefault {
        enabled: bool,
        limits: AddDefault,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct ReportsStrict {
        enabled: bool,
        limits: LimitNew,
    }

    #[derive(Serialize, Deserialize, Default, Debug, PartialEq, Eq)]
    struct ReportsCompat {
        enabled: bool,
        limits: LimitCompat,
    }

    impl_reports_group!(ReportsOld);
    impl_reports_group!(ReportsOnlyAdd);
    impl_reports_group!(ReportsAddWithDefault);
    impl_reports_group!(ReportsStrict);
    impl_reports_group!(ReportsCompat);

    #[derive(Default)]
    struct WarnFields(Mutex<Vec<String>>);

    struct FieldVisitor(Vec<String>);

    impl Visit for FieldVisitor {
        fn record_str(&mut self, field: &Field, value: &str) {
            if field.name() == "field" {
                self.0.push(value.to_owned());
            }
        }

        fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
            if field.name() == "field" {
                self.0
                    .push(format!("{value:?}").trim_matches('"').to_owned());
            }
        }
    }

    struct CaptureWarns(Arc<WarnFields>);

    impl Subscriber for CaptureWarns {
        fn enabled(&self, _: &Metadata<'_>) -> bool {
            true
        }

        fn new_span(&self, _: &Attributes<'_>) -> Id {
            Id::from_u64(1)
        }

        fn record(&self, _: &Id, _: &Record<'_>) {}

        fn record_follows_from(&self, _: &Id, _: &Id) {}

        fn event(&self, event: &Event<'_>) {
            if *event.metadata().level() == tracing::Level::WARN {
                let mut visitor = FieldVisitor(Vec::new());
                event.record(&mut visitor);
                self.0.0.lock().unwrap().extend(visitor.0);
            }
        }

        fn enter(&self, _: &Id) {}

        fn exit(&self, _: &Id) {}
    }

    async fn open_groups(url: &str, migrate: bool) -> Groups {
        let db = Arc::new(Database::connect(url).await.unwrap());
        let tables = SettingsTables::default();
        if migrate {
            let manager = SchemaManager::new(&*db);
            for mig in SettingsPlugin::migrations() {
                mig.up(&manager).await.unwrap();
            }
        }
        let store = Arc::new(SqlSettingsStore::new(db, tables));
        Groups::new(store)
    }

    fn temp_sqlite_url() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.sqlite");
        let url = format!("sqlite://{}?mode=rwc", path.display());
        (dir, url)
    }

    async fn seed_old(url: &str) {
        let groups = open_groups(url, true).await;
        let ver = save_group(
            &groups,
            &ReportsOld {
                enabled: false,
                limits: LimitOld {
                    daily: 50,
                    legacy: 9,
                },
                legacy_top: 33,
            },
            0,
        )
        .await
        .unwrap();
        assert_eq!(ver, 1);
    }

    #[tokio::test]
    async fn only_add_without_default_warns_on_read_and_refuses_save_preserving_v1() {
        pin_callsite_interest();
        let (_dir, url) = temp_sqlite_url();
        seed_old(&url).await;

        let groups_b = open_groups(&url, false).await;
        let warns = Arc::new(WarnFields::default());
        let guard = tracing::subscriber::set_default(CaptureWarns(warns.clone()));
        let (mut next, v) = groups_b.read::<ReportsOnlyAdd>().await.unwrap();
        drop(guard);
        assert_eq!(v, 1);
        assert_eq!(next.limits.daily, 0);
        assert_eq!(next.limits.monthly, 0);
        assert!(
            warns.0.lock().unwrap().iter().any(|f| f == "limits"),
            "{:?}",
            warns.0.lock().unwrap()
        );

        next.enabled = true;
        let err = save_group(&groups_b, &next, v).await.unwrap_err();
        assert_eq!(
            err,
            SettingsError::NestedDecodeFailed {
                group: "reports".to_owned(),
                fields: vec!["limits".to_owned()],
            }
        );
        let app_err = AppErr::from(err);
        assert_eq!(app_err.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(app_err.code(), Some("settings_nested_decode_failed"));
        assert!(app_err.to_string().contains("limits"), "{app_err}");

        let groups_c = open_groups(&url, false).await;
        let (read, rv) = groups_c.read::<ReportsOld>().await.unwrap();
        let (raw, raw_v) = groups_c.read::<ReportsRaw>().await.unwrap();
        assert_eq!(rv, 1);
        assert_eq!(raw_v, 1);
        assert!(!read.enabled);
        assert_eq!(read.legacy_top, 33);
        assert_eq!(read.limits.daily, 50);
        assert_eq!(read.limits.legacy, 9);
        assert_eq!(raw.limits["daily"], 50);
        assert_eq!(raw.limits["legacy"], 9);
    }

    #[tokio::test]
    async fn add_with_serde_default_preserves_nested_and_top_level_values() {
        let (_dir, url) = temp_sqlite_url();
        seed_old(&url).await;

        let groups_b = open_groups(&url, false).await;
        let (mut next, v) = groups_b.read::<ReportsAddWithDefault>().await.unwrap();
        assert_eq!(v, 1);
        assert_eq!(next.limits.daily, 50);
        assert_eq!(next.limits.legacy, 9);
        assert_eq!(next.limits.monthly, 0);
        next.enabled = true;
        let v2 = save_group(&groups_b, &next, v).await.unwrap();
        assert_eq!(v2, 2);

        let groups_c = open_groups(&url, false).await;
        let (read, rv) = groups_c.read::<ReportsOld>().await.unwrap();
        let (raw, _) = groups_c.read::<ReportsRaw>().await.unwrap();
        assert_eq!(rv, 2);
        assert!(read.enabled);
        assert_eq!(read.legacy_top, 33);
        assert_eq!(read.limits.daily, 50);
        assert_eq!(read.limits.legacy, 9);
        assert_eq!(raw.limits["daily"], 50);
        assert_eq!(raw.limits["legacy"], 9);
        assert_eq!(raw.limits["monthly"], 0);
    }

    #[tokio::test]
    async fn strict_add_and_drop_without_default_refuses_save_and_keeps_v1() {
        pin_callsite_interest();
        let (_dir, url) = temp_sqlite_url();
        seed_old(&url).await;

        let groups_b = open_groups(&url, false).await;
        let warns = Arc::new(WarnFields::default());
        let guard = tracing::subscriber::set_default(CaptureWarns(warns.clone()));
        let (mut next, v) = groups_b.read::<ReportsStrict>().await.unwrap();
        drop(guard);
        assert_eq!(v, 1);
        assert_eq!(next.limits.daily, 0);
        assert_eq!(next.limits.monthly, 0);
        assert!(
            warns.0.lock().unwrap().iter().any(|f| f == "limits"),
            "{:?}",
            warns.0.lock().unwrap()
        );

        next.enabled = true;
        let err = save_group(&groups_b, &next, v).await.unwrap_err();
        assert_eq!(
            err,
            SettingsError::NestedDecodeFailed {
                group: "reports".to_owned(),
                fields: vec!["limits".to_owned()],
            }
        );

        let groups_c = open_groups(&url, false).await;
        let (read, rv) = groups_c.read::<ReportsOld>().await.unwrap();
        let (raw, _) = groups_c.read::<ReportsRaw>().await.unwrap();
        assert_eq!(rv, 1);
        assert!(!read.enabled);
        assert_eq!(read.legacy_top, 33);
        assert_eq!(raw.limits["daily"], 50);
        assert_eq!(raw.limits["legacy"], 9);
    }

    #[tokio::test]
    async fn compat_add_and_drop_with_default_saves_without_recursive_merge() {
        let (_dir, url) = temp_sqlite_url();
        seed_old(&url).await;

        let groups_b = open_groups(&url, false).await;
        let (mut next, v) = groups_b.read::<ReportsCompat>().await.unwrap();
        assert_eq!(v, 1);
        assert_eq!(next.limits.daily, 50);
        assert_eq!(next.limits.monthly, 0);
        next.enabled = true;
        let v2 = save_group(&groups_b, &next, v).await.unwrap();
        assert_eq!(v2, 2);

        let groups_c = open_groups(&url, false).await;
        let (read, rv) = groups_c.read::<ReportsOld>().await.unwrap();
        let (raw, _) = groups_c.read::<ReportsRaw>().await.unwrap();
        assert_eq!(rv, 2);
        assert!(read.enabled);
        assert_eq!(read.legacy_top, 33);
        assert_eq!(raw.limits["daily"], 50);
        assert_eq!(raw.limits["monthly"], 0);
        assert!(raw.limits.get("legacy").is_none());
    }
}
