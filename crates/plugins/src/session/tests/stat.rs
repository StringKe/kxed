use crate::session::{
    MemorySessionStore, SessionBackend, SessionClass, SessionKey, SessionPlugin, StoredRecord,
};
use kxed_core::command::{Output, ParsedArgs, command_registrations};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, StatusCode};
use time::{Duration, OffsetDateTime};
use tower_sessions_core::session::Id;

async fn session_stat(ctx: &AppCtx) -> Result<Output, AppErr> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == ["session", "stat"])
        .expect("session stat is declared");
    let parsed = (registration.parse)(&ParsedArgs::new()).unwrap();
    (registration.run)(parsed, ctx.clone()).await
}

fn stored(class: SessionClass) -> StoredRecord {
    StoredRecord {
        bytes: b"{}".to_vec(),
        expiry: OffsetDateTime::now_utc() + Duration::hours(1),
        class,
    }
}

#[tokio::test]
async fn moka_counts_both_pools_without_deleted_records() {
    let store = MemorySessionStore::new(8, 8);
    let key = || SessionKey::of(&Id::default());
    let deleted = key();
    assert!(
        store
            .create(key(), &stored(SessionClass::Authenticated))
            .await
            .unwrap()
    );
    assert!(
        store
            .create(key(), &stored(SessionClass::Anonymous))
            .await
            .unwrap()
    );
    assert!(
        store
            .create(deleted, &stored(SessionClass::Anonymous))
            .await
            .unwrap()
    );
    store.delete(deleted).await.unwrap();
    assert_eq!(store.count().await.unwrap(), Some(2));
}

/// 命令进程里的 memory store 是空的，计数只会误导，命令以 503 拒绝（退出 69）。
#[tokio::test]
async fn session_stat_refuses_a_process_local_store() {
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .unwrap();
    let error = session_stat(running.app())
        .await
        .expect_err("memory store must be refused");
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
    running.shutdown().await.unwrap();
}

/// 应用自带的 backend 作用域由调用方决定，命令照常计数并报告实现类型。
#[tokio::test]
async fn session_stat_reports_the_backend_of_a_caller_defined_store() {
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::backend(MemorySessionStore::new(8, 8)))
        .boot()
        .await
        .unwrap();
    let output = session_stat(running.app()).await.unwrap();
    assert_eq!(
        output.to_json(),
        serde_json::json!({"backend": "MemorySessionStore", "sessions": 0})
    );
    running.shutdown().await.unwrap();
}

/// 没有 SessionPlugin 的上下文以 422 加稳定 code 拒绝（退出 1）。
#[tokio::test]
async fn session_stat_without_the_plugin_has_a_stable_code() {
    let ctx = AppCtx::new(kxed_core::plugin::AppState::default());
    let error = session_stat(&ctx).await.expect_err("no store is published");
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(error.code(), Some("session_store_not_registered"));
}
