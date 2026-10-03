use kxed::plugin::{Plugin, PluginBuild, PluginResult};
use kxed::testing::PluginHarness;

struct FacadeProbe;

impl Plugin for FacadeProbe {
    fn build(&mut self, ctx: &mut PluginBuild) -> PluginResult {
        ctx.provide(47_usize)?;
        Ok(())
    }
}

#[tokio::test]
async fn facade_exposes_the_plugin_harness() {
    let mut running = PluginHarness::new()
        .plugin(FacadeProbe)
        .boot()
        .await
        .unwrap();
    assert_eq!(*running.require_state::<usize>().unwrap(), 47);
    running.shutdown().await.unwrap();
}

struct Greeting(&'static str);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_test_app_serves_provided_state_on_ephemeral_ports() {
    let app = kxed::App::new()
        .provide(Greeting("hello from state"))
        .routes(|router| {
            router.get("/greeting", |ctx: kxed::AppCtx| async move {
                ctx.state::<Greeting>()
                    .map_or("missing", |greeting| greeting.0)
            });
        });
    let running = kxed::testing::TestApp::start(app).await.unwrap();
    assert!(running.http_addr().ip().is_loopback());
    let response = crate::transport_limits::http_get(running.http, "/greeting", "").await;
    assert_eq!(running.state::<Greeting>().unwrap().0, "hello from state");
    running.shutdown().await.unwrap();
    assert!(response.ends_with("hello from state"), "{response}");
}

#[tokio::test]
async fn providing_the_same_type_twice_fails_startup() {
    let app = kxed::App::new()
        .provide(Greeting("first"))
        .provide(Greeting("second"));
    assert!(kxed::testing::TestApp::start(app).await.is_err());
}
