use crate::identity::compat::UtcTimestamp;
use crate::identity::config::IdentityConfig;
use crate::identity::model::{SessionKind, UserSession};
use crate::identity::plugin::IdentityPlugin;
use crate::identity::store::{IdentityStore, MemoryIdentityStore};
use kxed_core::ProcessRole;
use kxed_core::crypto::{AppKey, AppKeyRing};
use kxed_core::plugin::BackgroundDrain;
use kxed_core::testing::{EVENT_LIMIT, PluginHarness};
use std::sync::Arc;
use std::time::Duration;

fn test_keyring() -> AppKeyRing {
    let raw: [u8; 64] = std::array::from_fn(|i| (i as u8).wrapping_mul(29).wrapping_add(11));
    AppKeyRing::new(AppKey::from_bytes(&raw).expect("valid app key"), None)
}

fn expired_session(id: i64, token_hash: &str) -> UserSession {
    let now = UtcTimestamp::now();
    let expired = now.checked_sub(Duration::from_secs(3600));
    UserSession {
        id,
        user_id: 100,
        realm_id: "default".to_owned(),
        session_kind: SessionKind::Web,
        token_hash: token_hash.to_owned(),
        device_id: None,
        device_name: None,
        impersonator_user_id: None,
        tenant_id: None,
        amr: Vec::new(),
        active_single_device_key: None,
        last_seen_ip: None,
        created_at: expired,
        last_seen_at: expired,
        expires_at: expired,
        absolute_expires_at: expired,
        revoked_at: None,
        revoked_reason: None,
    }
}

#[tokio::test]
async fn web_role_skips_identity_cleanup_while_worker_runs_and_respects_drain() {
    let web_store = Arc::new(MemoryIdentityStore::new());
    web_store
        .insert_session(expired_session(1, "hash_web_expired"))
        .await
        .unwrap();

    let mut web = PluginHarness::new()
        .state(ProcessRole::Web)
        .plugin(
            IdentityPlugin::with_store(Arc::clone(&web_store) as _)
                .with_config(IdentityConfig::default())
                .with_keyring(test_keyring())
                .without_routes()
                .with_cleanup_interval_for_test(Duration::from_millis(20)),
        )
        .boot()
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(120)).await;
    assert!(
        web_store.find_session_by_id(1).await.unwrap().is_some(),
        "role = web must skip identity-cleanup DB purge"
    );
    web.shutdown().await.unwrap();

    let worker_store = Arc::new(MemoryIdentityStore::new());
    worker_store
        .insert_session(expired_session(2, "hash_worker_paused"))
        .await
        .unwrap();
    let mut worker = PluginHarness::new()
        .state(ProcessRole::Worker)
        .plugin(
            IdentityPlugin::with_store(Arc::clone(&worker_store) as _)
                .with_config(IdentityConfig::default())
                .with_keyring(test_keyring())
                .without_routes()
                .with_cleanup_interval_for_test(Duration::from_millis(20)),
        )
        .boot()
        .await
        .unwrap();

    let drain = worker
        .state::<BackgroundDrain>()
        .expect("harness installs BackgroundDrain");
    tokio::time::timeout(EVENT_LIMIT, async {
        while worker_store.find_session_by_id(2).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("worker role must purge expired sessions");

    drain.begin_drain();
    worker_store
        .insert_session(expired_session(3, "hash_worker_draining"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(
        worker_store.find_session_by_id(3).await.unwrap().is_some(),
        "identity-cleanup must pause while BackgroundDrain is active"
    );

    assert!(drain.cancel_drain());
    tokio::time::timeout(EVENT_LIMIT, async {
        while worker_store.find_session_by_id(3).await.unwrap().is_some() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("resuming drain must purge newly expired session");
    worker.shutdown().await.unwrap();
}

#[cfg(feature = "settings")]
mod settings_sync_tests {
    use super::*;
    use crate::identity::compat::AuditActorStamp;
    use crate::identity::config::RuntimePolicyOverrides;
    use crate::identity::hooks::RiskCtx;
    use crate::identity::model::{IdentityType, UserKind};
    use crate::identity::service::IdentityHandle;
    use crate::identity::sync_runtime_overrides_from_settings;
    use crate::identity::types::RegisterRequest;
    use crate::settings::{
        FeatureFlagStore, FeatureOverrideRow, FeatureStoreFuture, FeaturesError, SettingsError,
        SettingsGroup, SettingsPlugin, SettingsRow, SettingsStore, SettingsStoreFuture,
    };
    use kxed_core::command::CommandProcess;
    use parking_lot::Mutex;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct MemorySettingsStore {
        loads: AtomicUsize,
        rows: Mutex<HashMap<String, SettingsRow>>,
    }

    impl MemorySettingsStore {
        fn set_overrides(&self, overrides: &RuntimePolicyOverrides, version: i64) {
            let payload = serde_json::to_string(overrides).expect("serialize overrides");
            self.rows.lock().insert(
                RuntimePolicyOverrides::NAME.to_owned(),
                SettingsRow {
                    name: RuntimePolicyOverrides::NAME.to_owned(),
                    payload,
                    version,
                },
            );
        }
    }

    impl SettingsStore for MemorySettingsStore {
        fn load(&self) -> SettingsStoreFuture<'_, Result<Vec<SettingsRow>, SettingsError>> {
            self.loads.fetch_add(1, Ordering::Relaxed);
            let rows = self.rows.lock().values().cloned().collect();
            Box::pin(async move { Ok(rows) })
        }

        fn save(
            &self,
            name: &str,
            payload: String,
            expected: i64,
            _changed: Vec<String>,
        ) -> SettingsStoreFuture<'_, Result<i64, SettingsError>> {
            let next = expected + 1;
            self.rows.lock().insert(
                name.to_owned(),
                SettingsRow {
                    name: name.to_owned(),
                    payload,
                    version: next,
                },
            );
            Box::pin(async move { Ok(next) })
        }
    }

    #[derive(Default)]
    struct EmptyFeatureStore;

    impl FeatureFlagStore for EmptyFeatureStore {
        fn load(&self) -> FeatureStoreFuture<'_, Result<Vec<FeatureOverrideRow>, FeaturesError>> {
            Box::pin(async { Ok(Vec::new()) })
        }

        fn write(
            &self,
            _feature: &str,
            _scope: &str,
            _active: bool,
        ) -> FeatureStoreFuture<'_, Result<(), FeaturesError>> {
            Box::pin(async { Ok(()) })
        }

        fn remove(
            &self,
            _feature: &str,
            _scope: &str,
        ) -> FeatureStoreFuture<'_, Result<bool, FeaturesError>> {
            Box::pin(async { Ok(false) })
        }
    }

    fn register_req(username: &str) -> RegisterRequest {
        RegisterRequest {
            realm_id: "default".to_owned(),
            kind: UserKind::Member,
            identity_type: IdentityType::Username,
            identifier: username.to_owned(),
            scope_override: None,
            password: None,
            display_name: None,
            preferred_locale: None,
            timezone: None,
            verified: true,
            verified_source: None,
            is_must_rotate_password: false,
            risk: RiskCtx::default(),
            actor: AuditActorStamp::system(),
        }
    }

    #[tokio::test]
    async fn web_role_skips_cleanup_but_continues_syncing_settings_overrides() {
        let identity_store = Arc::new(MemoryIdentityStore::new());
        identity_store
            .insert_session(expired_session(10, "hash_web_settings_sync"))
            .await
            .unwrap();
        let settings_store = Arc::new(MemorySettingsStore::default());

        let mut running = PluginHarness::new()
            .state(ProcessRole::Web)
            .config_override("settings.refresh_interval", "20ms")
            .plugin(
                SettingsPlugin::new()
                    .with_settings_store(Arc::clone(&settings_store) as _)
                    .with_feature_store(Arc::new(EmptyFeatureStore)),
            )
            .plugin(
                IdentityPlugin::with_store(Arc::clone(&identity_store) as _)
                    .with_config(IdentityConfig::default())
                    .with_keyring(test_keyring())
                    .without_routes()
                    .with_cleanup_interval_for_test(Duration::from_millis(20))
                    .with_settings_sync_interval(Duration::from_millis(20)),
            )
            .boot()
            .await
            .unwrap();

        let handle = running
            .state::<IdentityHandle>()
            .expect("IdentityHandle registered");
        assert!(handle.register(register_req("before_pause")).await.is_ok());

        // 运行期在共享 Settings 中关闭自助注册；role = web 必须周期拉取并生效，但不能触发写库清理。
        settings_store.set_overrides(
            &RuntimePolicyOverrides {
                self_registration_enabled: Some(false),
                ..RuntimePolicyOverrides::default()
            },
            1,
        );

        tokio::time::timeout(EVENT_LIMIT, async {
            loop {
                match handle.register(register_req("after_pause")).await {
                    Err(err) if err.machine_code() == "feature_disabled" => break,
                    _ => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
        })
        .await
        .expect("web role must keep syncing Settings runtime policy overrides");

        assert!(
            identity_store
                .find_session_by_id(10)
                .await
                .unwrap()
                .is_some(),
            "web role must still skip identity-cleanup even while identity-settings-sync runs"
        );
        running.shutdown().await.unwrap();
    }

    /// 应用插件在自己的 `start` 里也会调用公开的同步函数；命令进程调用它时不能读设置表。
    #[tokio::test]
    async fn a_command_process_never_loads_settings_for_overrides() {
        let settings_store = Arc::new(MemorySettingsStore::default());
        let mut running = PluginHarness::new()
            .state(CommandProcess)
            .plugin(
                SettingsPlugin::new()
                    .with_settings_store(Arc::clone(&settings_store) as _)
                    .with_feature_store(Arc::new(EmptyFeatureStore)),
            )
            .plugin(
                IdentityPlugin::with_store(Arc::new(MemoryIdentityStore::new()))
                    .with_config(IdentityConfig::default())
                    .with_keyring(test_keyring())
                    .without_routes(),
            )
            .boot()
            .await
            .unwrap();
        let handle = running.state::<IdentityHandle>().unwrap();
        sync_runtime_overrides_from_settings(&running.app_state(), &handle).await;
        assert_eq!(settings_store.loads.load(Ordering::Relaxed), 0);
        running.shutdown().await.unwrap();
    }
}
