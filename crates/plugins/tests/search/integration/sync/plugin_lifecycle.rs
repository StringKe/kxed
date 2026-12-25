//! 托管 relay 的回滚：后面的 plugin 在 start 里失败或被取消时，SearchPlugin 走同一条退出路径，依赖方在两轮 drain 里仍能写 outbox，relay 停下并交还租约。
//! 租约设为 1 小时：没有交还的行在重启后一个 `EVENT_LIMIT` 内领不到，重启的进程排空即证明交还。

use crate::support::until_async;
use crate::sync::support::{Item, TABLE, item};
use kxed_core::plugin::{
    AppState, LifecyclePhase, Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult,
    PluginRun, PluginStop,
};
use kxed_core::testing::PluginHarness;
use kxed_core::{ConfigLoader, ProcessTopology};
use kxed_plugins::seaorm::SeaOrmPlugin;
use kxed_plugins::seaorm::sea_orm::sea_query::{ColumnDef, Table};
use kxed_plugins::seaorm::sea_orm::{
    ActiveModelTrait, ActiveValue::Set, ConnectionTrait, DatabaseConnection,
};
use kxed_plugins::search::sync::{SyncRegistry, SyncRelay};
use kxed_plugins::search::{Search, SearchCapability, SearchPlugin, Searchable};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

const OVERRIDES: [(&str, &str); 4] = [
    ("search.engine", "memory"),
    ("search.sync.enabled", "true"),
    ("search.sync.poll_interval", "10ms"),
    ("search.sync.lease_duration", "1h"),
];

#[derive(Clone, Copy)]
enum Outcome {
    Fail,
    Hang,
}

/// 依赖 Search 的 plugin：每个生命周期阶段登记一行变更，记下自己走过的阶段。
struct Dependent {
    seen: Arc<Mutex<Vec<&'static str>>>,
    outcome: Outcome,
    entered: Arc<Notify>,
}

impl Dependent {
    fn new(outcome: Outcome) -> Self {
        Self {
            seen: Arc::new(Mutex::new(Vec::new())),
            outcome,
            entered: Arc::new(Notify::new()),
        }
    }

    async fn record(&self, state: &AppState, id: i64, phase: &'static str) -> PluginResult {
        let db = state.require::<DatabaseConnection>()?;
        let search = state.require::<Search>()?;
        let model = item::ActiveModel {
            id: Set(id),
            title: Set(phase.to_owned()),
            hidden: Set(false),
        }
        .insert(&*db)
        .await
        .map_err(|error| PluginError::message(error.to_string()))?;
        search
            .record::<Item>(&db, &model)
            .await
            .map_err(|error| PluginError::message(error.to_string()))?;
        self.seen.lock().unwrap().push(phase);
        Ok(())
    }
}

impl Plugin for Dependent {
    fn declare(&self, declaration: &mut PluginDeclaration) {
        declaration.require_capability::<SearchCapability>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let db = ctx.require_state::<DatabaseConnection>()?;
        let table = Table::create()
            .table(TABLE)
            .if_not_exists()
            .col(ColumnDef::new("id").big_integer().not_null().primary_key())
            .col(ColumnDef::new("title").string_len(128).not_null())
            .col(ColumnDef::new("hidden").boolean().not_null())
            .to_owned();
        db.execute(&table)
            .await
            .map_err(|error| PluginError::message(error.to_string()))?;
        self.record(&ctx.app_state(), 1, "start").await?;
        match self.outcome {
            Outcome::Fail => Err(PluginError::message("dependent startup failed")),
            Outcome::Hang => {
                self.entered.notify_one();
                std::future::pending().await
            }
        }
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record(&ctx.app_state(), 2, "begin_drain").await
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        self.record(&ctx.app_state(), 3, "drain").await
    }
}

fn plugin() -> SearchPlugin {
    SearchPlugin::new().with_sync(SyncRegistry::new().register::<Item>())
}

fn database() -> (tempfile::TempDir, String) {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("lifecycle.db").display()
    );
    (dir, url)
}

/// 重新启动同一个库：relay 领到上一轮留下的全部变更并排空，没有 dead letter。
async fn restart_drains(url: &str) {
    let mut harness = PluginHarness::new().config_override("database.url", url);
    for (path, value) in OVERRIDES {
        harness = harness.config_override(path, value);
    }
    let mut running = harness
        .plugin(SeaOrmPlugin::new())
        .plugin(plugin())
        .boot()
        .await
        .unwrap();
    assert!(
        !running
            .require_state::<SyncRelay>()
            .unwrap()
            .owner()
            .is_empty()
    );
    let search = running.require_state::<Search>().unwrap();
    until_async("the restarted relay to drain the outbox", async || {
        let status = search.sync_status(Item::INDEX).await.unwrap();
        assert_eq!(status.dead_letters, 0, "{status:?}");
        status.pending == 0
    })
    .await;
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_later_start_failure_rolls_back_the_relay_and_a_restart_succeeds() {
    let (_dir, url) = database();
    let dependent = Dependent::new(Outcome::Fail);
    let seen = dependent.seen.clone();
    let mut harness = PluginHarness::new().config_override("database.url", url.as_str());
    for (path, value) in OVERRIDES {
        harness = harness.config_override(path, value);
    }
    let harness = harness
        .plugin(SeaOrmPlugin::new())
        .plugin(plugin())
        .plugin(dependent);
    let error = harness.boot().await.err().expect("the dependent fails");
    assert!(
        error.to_string().contains("dependent startup failed"),
        "{error}"
    );
    assert_eq!(*seen.lock().unwrap(), ["start", "begin_drain", "drain"]);
    restart_drains(&url).await;
}

#[tokio::test]
async fn a_cancelled_boot_rolls_back_the_relay_and_a_restart_succeeds() {
    let (_dir, url) = database();
    let mut config = ConfigLoader::testing()
        .with_override("database.url", url.as_str())
        .unwrap();
    for (path, value) in OVERRIDES {
        config = config.with_override(path, value).unwrap();
    }
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(config.load().unwrap())
        .unwrap();
    manager
        .provide_framework_state(ProcessTopology::default())
        .unwrap();
    let dependent = Dependent::new(Outcome::Hang);
    let (seen, entered) = (dependent.seen.clone(), dependent.entered.clone());
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.register(plugin()).unwrap();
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
    restart_drains(&url).await;
}
