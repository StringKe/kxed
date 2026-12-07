use crate::support::Fixture;
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::i18n::{I18n, I18nCapability, I18nPlugin, Locale};
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Seen = Arc<Mutex<Vec<String>>>;

/// 依赖方在每个阶段取一次文案，再按 `outcome` 成功、失败或挂起。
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

    fn record(&self, round: &str, i18n: &I18n) {
        let text = i18n.t(&Locale::en(), "greeting");
        self.seen.lock().unwrap().push(format!("{round}:{text}"));
    }

    fn probe(&self, ctx: &PluginStop, round: &str) -> PluginResult {
        self.record(round, &*ctx.require_state::<I18n>()?);
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<I18nCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.record("start", &*ctx.require_state::<I18n>()?);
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

const ROUNDS: [&str; 3] = ["start:Hello", "begin_drain:Hello", "drain:Hello"];

#[tokio::test]
async fn a_dependent_without_the_plugin_fails_registration() {
    let seen = seen();
    let error = kxed_core::testing::PluginHarness::new()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .err()
        .expect("the capability has no provider");
    assert!(error.to_string().contains("I18nCapability"), "{error}");
    assert!(seen.lock().unwrap().is_empty());
}

#[tokio::test]
async fn messages_stay_available_through_both_drain_rounds_and_shutdown_stops_the_plugin() {
    let fixture = Fixture::standard();
    let seen = seen();
    let mut running = fixture
        .harness()
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .unwrap();
    assert!(running.status::<I18nPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    running.shutdown().await.unwrap();
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let fixture = Fixture::standard();
    let seen = seen();
    let error = fixture
        .harness()
        .plugin(Dependent::new(&seen, Outcome::Fail))
        .plugin(I18nPlugin::new())
        .boot()
        .await
        .err()
        .expect("the dependent fails start");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), ROUNDS);
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let fixture = Fixture::standard();
    let seen = seen();
    let mut manager = PluginManager::new();
    let config = ConfigLoader::testing()
        .with_override("i18n.dir", fixture.dir().to_str().unwrap())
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
    manager.register(I18nPlugin::new()).unwrap();
    let boot = tokio::time::timeout(Duration::from_millis(200), manager.boot()).await;
    assert!(boot.is_err(), "the hanging dependent never finishes start");
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(seen.lock().unwrap()[0], "start:Hello");
}

#[tokio::test]
async fn declarative_bundles_boot_without_disk_directory_and_serve_all_locales() {
    let config = ConfigLoader::testing()
        .with_override("i18n.dir", "/nonexistent/i18n/dir")
        .unwrap()
        .load()
        .unwrap();
    let plugin = I18nPlugin::with_locales("zh-CN", ["zh-CN", "en"])
        .with_bundle("zh-CN", "greeting = 你好")
        .with_bundles([("en", "greeting = Hello"), ("zh-CN", "farewell = 再见")]);
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.register(plugin).unwrap();
    manager
        .boot()
        .await
        .expect("declarative bundles should boot without disk directory");
    let i18n = manager.app_state().get::<I18n>().expect("I18n state");
    assert_eq!(i18n.default_locale().as_str(), "zh-CN");
    assert_eq!(i18n.t(&Locale::parse("zh-CN").unwrap(), "greeting"), "你好");
    assert_eq!(i18n.t(&Locale::parse("zh-CN").unwrap(), "farewell"), "再见");
    assert_eq!(i18n.t(&Locale::en(), "greeting"), "Hello");
    manager.shutdown().await.unwrap();
}
