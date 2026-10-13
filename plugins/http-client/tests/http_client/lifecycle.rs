//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能发出站请求。

use kxed_core::plugin::{
    AppState, LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult,
    PluginRun, PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, ConfigLoader, ProcessTopology};
use kxed_plugin_http_client::{
    AppCtxHttp, FakeResponse, HttpClient, HttpClientCapability, HttpClientPlugin, HttpFake, Method,
};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Seen = Arc<Mutex<Vec<String>>>;

const PING: &str = "https://probe.example.com/ping";
const BOOT_WINDOW: Duration = Duration::from_millis(200);

struct Dependent {
    seen: Seen,
    outcome: Outcome,
}

#[derive(Clone, Copy)]
enum Outcome {
    Succeed,
    Fail,
    Hang,
}

impl Dependent {
    fn new(seen: &Seen, outcome: Outcome) -> Self {
        Self {
            seen: seen.clone(),
            outcome,
        }
    }

    async fn ping(&self, client: &HttpClient, round: &str) -> PluginResult {
        let body = client
            .get(PING)
            .text()
            .await
            .map_err(|error| error.to_string())?;
        self.seen.lock().unwrap().push(format!("{round}:{body}"));
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<HttpClientCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.ping(&*ctx.require_state::<HttpClient>()?, "start")
            .await?;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => std::future::pending().await,
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.ping(&*ctx.require_state::<HttpClient>()?, "begin_drain")
            .await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.ping(&*ctx.require_state::<HttpClient>()?, "drain")
            .await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

fn ping_fake() -> HttpFake {
    HttpFake::new()
        .route(Method::GET, PING, |_| FakeResponse::text("ok"))
        .prevent_stray()
}

#[tokio::test]
async fn a_dependent_without_the_plugin_fails_registration() {
    let seen = seen();
    let error = PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .err()
        .expect("the capability has no provider");
    assert!(
        error.to_string().contains("HttpClientCapability"),
        "{error}"
    );
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn the_client_stays_usable_through_both_drain_rounds_and_shutdown_stops_the_plugin() {
    let seen = seen();
    let mut running = PluginHarness::new()
        .state(ping_fake())
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<HttpClientPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(
        *seen.lock().unwrap(),
        ["start:ok", "begin_drain:ok", "drain:ok"]
    );
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let seen = seen();
    let error = PluginHarness::new()
        .state(ping_fake())
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .plugin(HttpClientPlugin::new())
        .boot()
        .await
        .err()
        .expect("the dependent fails start");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        ["start:ok", "begin_drain:ok", "drain:ok"],
        "rollback runs the shared exit path while the client stays usable"
    );
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let seen = seen();
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide(ping_fake()).unwrap();
    manager
        .register(Dependent::new(&seen, Outcome::Hang))
        .unwrap();
    manager.register(HttpClientPlugin::new()).unwrap();
    let boot = tokio::time::timeout(BOOT_WINDOW, manager.boot()).await;
    assert!(boot.is_err(), "the hanging dependent never finishes start");
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(
        *seen.lock().unwrap(),
        ["start:ok", "begin_drain:ok", "drain:ok"]
    );
}

#[test]
fn a_context_without_the_plugin_reports_the_missing_state() {
    let error = AppCtx::new(AppState::default()).http().unwrap_err();
    assert_eq!(
        (error.status().as_u16(), error.code()),
        (500, Some("state_missing"))
    );
}
