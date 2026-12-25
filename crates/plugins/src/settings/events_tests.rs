use crate::settings::flags::store::{FeatureFlagStore, FeatureOverrideRow, FeatureStoreFuture};
use crate::settings::groups::store::{SettingsRow, SettingsStore, SettingsStoreFuture};
use crate::settings::{
    AppCtxFeatures, AppCtxSettings, FeatureFlagChangeAction, FeatureFlagChangedEvent,
    FeatureRollout, SettingChangedEvent, SettingsError, SettingsGroup, SettingsPlugin,
};
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use kxed_runtime::event::{EventPlugin, EventService};
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct SyncedGroup {
    rate_limit: u32,
}

impl SettingsGroup for SyncedGroup {
    const NAME: &'static str = "synced_group";
    const LABEL: &'static str = "Synced";
    const FIELDS: &'static [crate::settings::SettingsField] = &[];
}

#[derive(Default)]
struct SharedMemorySettings {
    rows: Mutex<HashMap<String, (String, i64)>>,
}

impl SettingsStore for SharedMemorySettings {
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
struct SharedMemoryFlags {
    rows: Mutex<HashMap<(String, String), bool>>,
}

impl FeatureFlagStore for SharedMemoryFlags {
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
async fn event_service_broadcast_triggers_immediate_settings_and_flag_reload() {
    let settings_store = Arc::new(SharedMemorySettings::default());
    let flag_store = Arc::new(SharedMemoryFlags::default());

    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut running = PluginHarness::new()
        .state(fabric)
        .config_override("settings.refresh_interval", "60s")
        .plugin(EventPlugin::new())
        .plugin(
            SettingsPlugin::new()
                .with_settings_store(settings_store.clone())
                .with_feature_store(flag_store.clone())
                .with_feature("instant-flag", FeatureRollout::none()),
        )
        .boot()
        .await
        .expect("boot with EventPlugin");

    let app = running.app().clone();
    let events = app.require_state::<EventService>().expect("EventService");

    // 模拟远端节点直接写入共享存储并广播事件，本节点无需等待 60s 轮询即可刷新快照。
    settings_store.rows.lock().unwrap().insert(
        "synced_group".to_owned(),
        (r#"{"rate_limit":42}"#.to_owned(), 1),
    );
    events
        .emit(SettingChangedEvent {
            group: "synced_group".to_owned(),
            changed_keys: vec!["rate_limit".to_owned()],
            version: 1,
            actor: "user:peer".to_owned(),
            occurred_at_ms: kxed_utils::time::now_unix_ms_i64(),
        })
        .expect("emit SettingChangedEvent");

    tokio::time::timeout(EVENT_LIMIT, async {
        loop {
            let (group, version) = app.settings::<SyncedGroup>().await.unwrap();
            if version == 1 && group.rate_limit == 42 {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("settings refreshed promptly on cluster event");

    flag_store
        .rows
        .lock()
        .unwrap()
        .insert(("instant-flag".to_owned(), String::new()), true);
    events
        .emit(FeatureFlagChangedEvent {
            flag: "instant-flag".to_owned(),
            scope: None,
            action: FeatureFlagChangeAction::Enabled,
            actor: "user:peer".to_owned(),
            occurred_at_ms: kxed_utils::time::now_unix_ms_i64(),
        })
        .expect("emit FeatureFlagChangedEvent");

    tokio::time::timeout(EVENT_LIMIT, async {
        let features = app.features().unwrap();
        while !features.is_enabled_sync("instant-flag") {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("feature flag refreshed promptly on cluster event");

    running.shutdown().await.expect("shutdown");
}
