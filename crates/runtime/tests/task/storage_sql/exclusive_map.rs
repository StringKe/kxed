//! 带互斥键的 Map 与 MapReduce root：root 的租约覆盖 mapper、等待 child 与 reduce 全程，同键的后一个 root 在前一个结束前不开始 map。
//! `Skip` 的后来者结算为取消是「此刻有一个 root 持有该键」的因果见证。

use super::service_support::{settings, until, Probe, ProbeState};
use super::support::DatabaseFixture;
use crate::storage_contract::graph_service_support::result;
use kxed_core::plugin::PluginManager;
use kxed_runtime::task::{
    ChildKey, ChildOutcomeOf, MapCtx, MapReduceTask, MapReport, MapTask, ReduceCtx, TaskMode,
    TaskOutcome, TaskService, TaskSpec,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::Semaphore;

static LEDGER_MAPS: AtomicUsize = AtomicUsize::new(0);
static TALLY_MAPS: AtomicUsize = AtomicUsize::new(0);
static TALLY_REDUCERS: AtomicUsize = AtomicUsize::new(0);
static TALLY_GATE: Semaphore = Semaphore::const_new(0);

/// 发出一个等闸门的 child：root 停在等待 child 的阶段。
#[derive(Serialize, Deserialize)]
struct Ledger;

impl TaskSpec for Ledger {
    type Output = MapReport;
    type Error = String;
    const KEY: u64 = 44_370;
    const NAME: &'static str = "test.exclusive-ledger";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::Map;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapTask for Ledger {
    type Child = Probe;

    async fn map(self, ctx: &MapCtx<Probe>) -> Result<(), String> {
        LEDGER_MAPS.fetch_add(1, Ordering::AcqRel);
        let probe = Probe {
            wait: true,
            failures: 0,
        };
        let key = ChildKey::new("0").unwrap();
        ctx.emit_child(key, probe)
            .await
            .map_err(|error| error.to_string())?;
        ctx.seal().await.map_err(|error| error.to_string())
    }
}

/// child 立即完成，reduce 等闸门：root 停在 reduce 阶段。
#[derive(Serialize, Deserialize)]
struct Tally;

impl TaskSpec for Tally {
    type Output = u32;
    type Error = String;
    const KEY: u64 = 44_371;
    const NAME: &'static str = "test.exclusive-tally";
    const VERSION: u32 = 1;
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 64;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
}

impl MapReduceTask for Tally {
    type Child = Probe;

    async fn map(&mut self, ctx: &MapCtx<Probe>) -> Result<(), String> {
        TALLY_MAPS.fetch_add(1, Ordering::AcqRel);
        let probe = Probe {
            wait: false,
            failures: 0,
        };
        let key = ChildKey::new("0").unwrap();
        ctx.emit_child(key, probe)
            .await
            .map_err(|error| error.to_string())?;
        ctx.seal().await.map_err(|error| error.to_string())
    }

    async fn reduce(self, ctx: &ReduceCtx<ChildOutcomeOf<Probe>>) -> Result<u32, String> {
        TALLY_REDUCERS.fetch_add(1, Ordering::AcqRel);
        TALLY_GATE.acquire().await.unwrap().forget();
        let mut children = 0;
        while ctx
            .next()
            .await
            .map_err(|error| error.to_string())?
            .is_some()
        {
            children += 1;
        }
        Ok(children)
    }
}

async fn host(fixture: &DatabaseFixture) -> (TaskService, Arc<ProbeState>, PluginManager) {
    let mut manager = PluginManager::new();
    let state = manager.provide(ProbeState::new(1)).unwrap();
    let store = Arc::new(fixture.store.clone());
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<Probe>().unwrap();
    service.register_map::<Ledger>().unwrap();
    service.register_map_reduce::<Tally>().unwrap();
    (service, state, manager)
}

#[tokio::test]
async fn an_exclusive_map_root_holds_its_key_while_its_children_run() {
    let fixture = DatabaseFixture::new().await;
    let (service, state, _manager) = host(&fixture).await;
    let submit = || service.submit(Ledger).max_result(512);
    let first = submit().exclusive("ledger").await.unwrap();
    let second = submit().exclusive("ledger").await.unwrap();
    until(|| state.attempts.lock().unwrap().len() == 1).await;
    let skipped = submit().exclusive_or_skip("ledger").await.unwrap();
    assert_eq!(result(&skipped).await.as_ref(), &TaskOutcome::Cancelled);
    assert_eq!(LEDGER_MAPS.load(Ordering::Acquire), 1);
    state.gate.add_permits(1);
    until(|| state.attempts.lock().unwrap().len() == 2).await;
    assert_eq!(LEDGER_MAPS.load(Ordering::Acquire), 2);
    state.gate.add_permits(1);
    for handle in [first, second] {
        let outcome = result(&handle).await;
        let TaskOutcome::Succeeded(report) = outcome.as_ref() else {
            panic!("{outcome:?}");
        };
        assert_eq!((report.accepted, report.succeeded), (1, 1));
    }
    service.shutdown().await.unwrap();
}

#[tokio::test]
async fn an_exclusive_map_reduce_root_holds_its_key_through_reduce() {
    let fixture = DatabaseFixture::new().await;
    let (service, _state, _manager) = host(&fixture).await;
    let submit = || service.submit(Tally).max_result(512);
    let first = submit().exclusive("tally").await.unwrap();
    let second = submit().exclusive("tally").await.unwrap();
    until(|| TALLY_REDUCERS.load(Ordering::Acquire) == 1).await;
    let skipped = submit().exclusive_or_skip("tally").await.unwrap();
    assert_eq!(result(&skipped).await.as_ref(), &TaskOutcome::Cancelled);
    assert_eq!(TALLY_MAPS.load(Ordering::Acquire), 1);
    TALLY_GATE.add_permits(1);
    until(|| TALLY_REDUCERS.load(Ordering::Acquire) == 2).await;
    assert_eq!(TALLY_MAPS.load(Ordering::Acquire), 2);
    TALLY_GATE.add_permits(1);
    for handle in [first, second] {
        assert_eq!(result(&handle).await.as_ref(), &TaskOutcome::Succeeded(1));
    }
    service.shutdown().await.unwrap();
}
