//! 排空预算耗尽测试：清理错误须在外层停机期限内返回，保留剩余活跃实体数与任务汇合状态信息。
//! 作为独立测试二进制运行以隔离进程级 `ResidentService` 单例。

use kxed_core::plugin::PluginManager;
use kxed_runtime::fabric::{CountingHandler, FabricHandle};
use kxed_runtime::resident::{
    DeactivateReason, Resident, ResidentCtx, ResidentId, ResidentPlugin, ResidentService,
    ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

/// `deactivate` 同步阻塞所在 worker，abort 无法抢占，模拟不响应取消的收尾。
struct Blocking;

impl Resident for Blocking {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.drain-budget-blocking";
    const KEY: u64 = 41_722;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Blocking)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        std::thread::sleep(Duration::from_millis(600))
    }
}

inventory::submit! {
    kxed_runtime::resident::ResidentRegistration {
        key: Blocking::KEY,
        name: Blocking::NAME,
        type_path: concat!(module_path!(), "::Blocking"),
        max_call_bytes: Blocking::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Blocking::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Blocking::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Blocking>,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_exhausted_drain_reports_remaining_entities_within_the_deadline() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_millis(150));
    manager.provide(fabric.clone()).unwrap();
    let settings = ResidentSettings {
        call_timeout: Duration::from_secs(2),
        deactivate_timeout: Duration::from_secs(2),
        idle_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    };
    manager.register(ResidentPlugin::new(settings)).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    service
        .resident::<Blocking>(ResidentId::new("room-budget").unwrap())
        .call(Unit)
        .await
        .unwrap();

    manager.begin_shutdown();
    let error = manager
        .shutdown()
        .await
        .expect_err("预算耗尽的 drain 不得以 Ok 收场")
        .to_string();
    assert!(
        error.contains("resident drain budget exhausted with 1 active entities"),
        "{error}"
    );
    assert!(error.contains("joined=false"), "{error}");
    assert!(!error.contains("exceeded"), "{error}");
    fabric.shutdown().await;
}
