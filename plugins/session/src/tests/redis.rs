use crate::SessionPlugin;
use kxed_core::testing::PluginHarness;

#[tokio::test]
async fn redis_sessions_require_the_shared_redis_plugin() {
    let error = PluginHarness::new()
        .plugin(SessionPlugin::redis())
        .boot()
        .await
        .err()
        .expect("missing Redis capability must fail")
        .to_string();
    assert!(error.contains("RedisCapability"), "{error}");
}
