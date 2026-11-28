use crate::support::Fixture;
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::templates::{Templates, TemplatesCapability, TemplatesPlugin};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Seen = Arc<Mutex<Vec<String>>>;

fn render(templates: &Templates) -> String {
    templates.render("page.html", ()).unwrap().into_body()
}

/// 依赖方在 start 里渲染一次，再按 `outcome` 成功、失败或挂起。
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

    fn record(&self, round: &str, templates: &Templates) {
        self.seen
            .lock()
            .unwrap()
            .push(format!("{round}:{}", render(templates)));
    }

    fn probe(&self, ctx: &PluginStop, round: &str) -> PluginResult {
        self.record(round, &*ctx.require_state::<Templates>()?);
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<TemplatesCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.record("start", &*ctx.require_state::<Templates>()?);
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => std::future::pending().await,
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.probe(&ctx, "begin_drain")
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.probe(&ctx, "drain")
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

#[tokio::test]
async fn a_dependent_without_the_plugin_fails_registration() {
    let seen = seen();
    let error = kxed_core::testing::PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .err()
        .expect("the capability has no provider");
    assert!(error.to_string().contains("TemplatesCapability"), "{error}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn templates_stay_usable_through_both_drain_rounds_and_shutdown_stops_the_plugin() {
    let fixture = Fixture::new(&[("page.html", "ok")]);
    let seen = seen();
    let mut running = fixture
        .harness()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .plugin(TemplatesPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<TemplatesPlugin>().unwrap().ready);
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
    let fixture = Fixture::new(&[("page.html", "ok")]);
    let seen = seen();
    let error = fixture
        .harness()
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .plugin(TemplatesPlugin::new())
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
        "rollback runs the shared exit path while templates stay renderable"
    );
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let fixture = Fixture::new(&[("page.html", "ok")]);
    let seen = seen();
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("templates.dir", fixture.dir().to_str().unwrap())
        .unwrap()
        .load()
        .unwrap();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager
        .register(Dependent::new(&seen, Outcome::Hang))
        .unwrap();
    manager.register(TemplatesPlugin::new()).unwrap();
    let boot = tokio::time::timeout(Duration::from_millis(200), manager.boot()).await;
    assert!(boot.is_err(), "the hanging dependent never finishes start");
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(seen.lock().unwrap()[0], "start:ok");
}
