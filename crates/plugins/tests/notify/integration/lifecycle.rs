//! 依赖声明、就绪、回滚（start 失败与被取消）、两轮 drain 与 shutdown：依赖方在 start 与两轮 drain 里都能发通知，停机时进行中的一轮把租约交还。

use crate::support::{
    FakePush, Paid, Reply, TestDb, outbox_rows, seaorm, serving, sqlite, until_async,
};
use kxed_core::plugin::{
    LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun,
    PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::notify::{NotifyCapability, NotifyPlugin, NotifyRelay, NotifyStore};
use kxed_plugins::seaorm::SeaOrmPlugin;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type Seen = Arc<Mutex<Vec<String>>>;

struct Dependent {
    seen: Seen,
    outcome: Outcome,
    entered: Arc<Notify>,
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
            entered: Arc::new(Notify::new()),
        }
    }

    async fn send(&self, store: &Arc<NotifyStore>, round: &str) -> PluginResult {
        store
            .notify(&crate::support::user("dependent"), Paid::database(1))
            .await
            .map_err(|error| error.to_string())?;
        self.seen.lock().unwrap().push(round.to_owned());
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<NotifyCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        self.send(&ctx.require_state::<NotifyStore>()?, "start")
            .await?;
        match self.outcome {
            Outcome::Succeed => Ok(()),
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.send(&ctx.require_state::<NotifyStore>()?, "begin_drain")
            .await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.send(&ctx.require_state::<NotifyStore>()?, "drain")
            .await
    }
}

fn seen() -> Seen {
    Arc::new(Mutex::new(Vec::new()))
}

/// 退出路径上写下的站内信条数：重新启动同一个库来读，证明上一轮的资源已经释放。
async fn stored(db: &TestDb) -> u64 {
    let mut running = serving(&db.url, &FakePush::new()).boot().await.unwrap();
    let store = running.require_state::<NotifyStore>().unwrap();
    let inbox = store.notifications(&crate::support::user("dependent"));
    let unread = inbox.unread_count().await.unwrap();
    running.shutdown().await.unwrap();
    unread
}

async fn boot_error(harness: PluginHarness) -> String {
    match harness.boot().await {
        Ok(mut running) => {
            running.shutdown().await.unwrap();
            panic!("boot must fail closed");
        }
        Err(error) => error.to_string(),
    }
}

#[tokio::test]
async fn notify_requires_the_seaorm_plugin() {
    let harness = PluginHarness::new()
        .state(FakePush::new().installed())
        .plugin(NotifyPlugin::new());
    let message = boot_error(harness).await;
    assert!(message.contains("requires missing plugin"), "{message}");
}

/// host 没有注入在线推送时启动失败，不带着一个永远推不出去的 push 通道运行。
#[tokio::test]
async fn a_host_without_the_push_installation_fails_start() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .plugin(seaorm())
        .plugin(NotifyPlugin::new());
    let message = boot_error(harness).await;
    assert!(message.contains("InstalledUserPush"), "{message}");
}

/// 应用的 Migrator 没有并入通知表时，服务进程启动失败并指出要加的迁移。
#[tokio::test]
async fn missing_tables_fail_the_serving_start_and_name_the_migrations() {
    let db = sqlite();
    let harness = PluginHarness::new()
        .config_override("database.url", db.url.as_str())
        .state(FakePush::new().installed())
        .plugin(SeaOrmPlugin::new())
        .plugin(NotifyPlugin::new());
    let message = boot_error(harness).await;
    assert!(message.contains("NotifyStore::migrations()"), "{message}");
}

#[tokio::test]
async fn the_store_stays_usable_through_both_drain_rounds_and_shutdown_stops_the_plugin() {
    let db = sqlite();
    let seen = seen();
    let mut running = serving(&db.url, &FakePush::new())
        .plugin(Dependent::new(&seen, Outcome::Succeed))
        .boot()
        .await
        .unwrap();
    assert!(running.status::<NotifyPlugin>().unwrap().ready);
    assert!(running.readiness().is_ready());
    assert!(
        !running
            .require_state::<NotifyRelay>()
            .unwrap()
            .owner()
            .is_empty()
    );
    running.shutdown().await.unwrap();
    assert!(running.is_shutdown());
    assert_eq!(running.lifecycle_phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
    assert_eq!(stored(&db).await, 3);
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_started_plugin() {
    let db = sqlite();
    let seen = seen();
    let harness = serving(&db.url, &FakePush::new()).plugin(Dependent::new(&seen, Outcome::Fail));
    let error = harness.boot().await.err().expect("the dependent fails");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(
        *seen.lock().unwrap(),
        ["start", "begin_drain", "drain"],
        "rollback runs the shared exit path while the store stays usable"
    );
    assert_eq!(stored(&db).await, 3);
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_through_the_shared_exit_path() {
    let db = sqlite();
    let seen = seen();
    let config = ConfigLoader::testing()
        .with_override("database.url", db.url.as_str())
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    manager.provide(FakePush::new().installed()).unwrap();
    let dependent = Dependent::new(&seen, Outcome::Hang);
    let entered = dependent.entered.clone();
    manager.register(seaorm()).unwrap();
    manager.register(NotifyPlugin::new()).unwrap();
    manager.register(dependent).unwrap();
    {
        let mut boot = Box::pin(manager.boot());
        tokio::select! {
            _ = &mut boot => panic!("the hanging dependent never finishes start"),
            () = entered.notified() => {}
        }
    }
    manager.shutdown().await.unwrap();
    assert_eq!(manager.lifecycle().phase(), LifecyclePhase::Stopped);
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
    assert_eq!(stored(&db).await, 3);
}

/// 停机时还在投递中的一轮被放弃：它领到的行交还并退还这次尝试，重启后的进程立即领到并送达。
#[tokio::test]
async fn drain_surrenders_the_round_in_flight_and_the_next_process_delivers_it() {
    let db = sqlite();
    let stuck = FakePush::new();
    stuck.always(Reply::Hold);
    let mut running = serving(&db.url, &stuck).boot().await.unwrap();
    let store = running.require_state::<NotifyStore>().unwrap();
    let sent = store
        .notify(&crate::support::user("7"), Paid::push(1))
        .await
        .unwrap();
    until_async("the relay to start delivering", async || {
        stuck.seen().len() == 1
    })
    .await;
    drop(store);
    running.shutdown().await.unwrap();
    assert_eq!(outbox_rows(&db.url).await, [(None, 0)]);

    let next = FakePush::new();
    let mut restarted = serving(&db.url, &next).boot().await.unwrap();
    until_async("the restarted relay to deliver", async || {
        next.seen().len() == 1
    })
    .await;
    assert_eq!(next.seen()[0].1.id, sent.id);
    until_async("the delivered row to leave the outbox", async || {
        outbox_rows(&db.url).await.is_empty()
    })
    .await;
    restarted.shutdown().await.unwrap();
}
