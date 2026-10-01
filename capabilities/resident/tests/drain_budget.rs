//! drain 预算耗尽时的 cleanup error 必须在外层期限内产出：join 越过期限会让 drain future 被整体丢弃，
//! 剩余实体数与是否 join 完成这两项事实只剩一条通用超时。
//! 独立测试二进制：`install_active` 是进程级单例，与其他走 plugin 启动的用例互斥。

use kxed_core::plugin::PluginManager;
use kxed_fabric::{CountingHandler, FabricHandle};
use kxed_resident::{
    DeactivateReason, Resident, ResidentCtx, ResidentFuture, ResidentId, ResidentPlugin,
    ResidentService, ResidentSettings,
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
    const NAMESPACE: &'static str = "kxed.resident.tests.drain-budget-blocking";
    const KIND: u16 = 41_722;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Blocking) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async { std::thread::sleep(Duration::from_millis(600)) })
    }
}

inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Blocking::KIND,
        namespace: Blocking::NAMESPACE,
        type_path: concat!(module_path!(), "::Blocking"),
        version: Blocking::VERSION,
        max_call_bytes: Blocking::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Blocking::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Blocking::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Blocking>,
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
        .of::<Blocking>(ResidentId::new("room-budget").unwrap())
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
