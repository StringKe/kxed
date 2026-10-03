use kxed_core::plugin::{Plugin, PluginDependencies, PluginFuture, PluginManager, PluginStart};
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_fabric::{CountingHandler, FabricHandle};
use kxed_presence::{PresencePlugin, PresenceService};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// 只数本 crate 的 warn；`set_default` 装在 current-thread runtime 上，plugin hook 在同一线程执行。
#[derive(Clone, Default)]
struct Warnings(Arc<AtomicUsize>);

impl Warnings {
    fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Subscriber for Warnings {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_presence")
    }

    fn event(&self, event: &Event<'_>) {
        if *event.metadata().level() == Level::WARN {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// 按 README 旧写法在业务 plugin 的 `start` 里用代码打开单登录。
struct EnableByCode;

impl Plugin for EnableByCode {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<PresencePlugin>();
    }

    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.require_state::<PresenceService>()?
                .runtime()
                .set_single_connection(true);
            Ok(())
        })
    }
}

async fn boot(
    topology: ProcessTopology,
    configured: Option<bool>,
    by_code: bool,
) -> Result<bool, String> {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut loader = ConfigLoader::testing();
    if let Some(configured) = configured {
        loader = loader
            .with_override("presence.single_connection", configured)
            .unwrap();
    }
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager.provide_framework_state(topology).unwrap();
    manager.provide(fabric.clone()).unwrap();
    manager.register(PresencePlugin::new()).unwrap();
    if by_code {
        manager.register(EnableByCode).unwrap();
    }
    let booted = manager.boot().await.map_err(|error| error.to_string());
    let enabled = manager
        .app_state()
        .get::<PresenceService>()
        .map(|service| service.runtime().single_connection());
    let _ = manager.shutdown().await;
    fabric.shutdown().await;
    booted.map(|()| enabled.unwrap_or(false))
}

#[tokio::test]
async fn single_login_is_off_by_default_and_the_config_key_turns_it_on() {
    assert!(!boot(ProcessTopology::single_process(), None, false)
        .await
        .unwrap());
    assert!(boot(ProcessTopology::cluster(), Some(true), false)
        .await
        .unwrap());
}

#[tokio::test]
async fn a_misspelled_presence_key_fails_the_boot() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let loader = ConfigLoader::testing()
        .with_override("presence.single_connections", true)
        .unwrap();
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(loader.load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::single_process())
        .unwrap();
    manager.provide(fabric.clone()).unwrap();
    manager.register(PresencePlugin::new()).unwrap();
    let error = manager.boot().await.unwrap_err().to_string();
    fabric.shutdown().await;
    assert!(error.contains("single_connections"), "{error}");
}

/// 只靠代码打开、没有配置声明时，集群里写一条 warn；N=1 与配置声明过都不写。
#[tokio::test]
async fn code_only_single_login_warns_once_in_a_cluster() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();

    assert!(boot(ProcessTopology::single_process(), None, true)
        .await
        .unwrap());
    assert_eq!(warnings.count(), 0);

    assert!(boot(ProcessTopology::cluster(), Some(true), true)
        .await
        .unwrap());
    assert_eq!(warnings.count(), 0);

    assert!(boot(ProcessTopology::cluster(), None, true).await.unwrap());
    assert_eq!(warnings.count(), 1);
}

/// 启动时是 N=1、运行期才被其他成员加入时，在加入那一刻写一次。
#[tokio::test]
async fn code_only_single_login_warns_when_the_process_joins_a_cluster_later() {
    let warnings = Warnings::default();
    let _guard = tracing::subscriber::set_default(warnings.clone());
    kxed_core::testing::pin_callsite_interest();

    let topology = ProcessTopology::single_process();
    assert!(boot(topology.clone(), None, true).await.unwrap());
    assert_eq!(warnings.count(), 0);
    topology.mark_clustered();
    topology.mark_clustered();
    assert_eq!(warnings.count(), 1);
}
