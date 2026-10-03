//! drain 预算耗尽后 abort 再 join 只用预留窗口：同步阻塞线程的 `deactivate` 等不完时 drain 照常返回，
//! 交给 shutdown 再 join，排在后面的 plugin 不被拖到全局期限。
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

struct Blocking;

impl Resident for Blocking {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.drain-abort-join";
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
        Box::pin(async { std::thread::sleep(Duration::from_secs(4)) })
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

/// 自愿收尾约 1.3s（call 200ms、deactivate 100ms、宽限 1s），预留 1s；阻塞 4s 的 `deactivate` 在 drain 的 join 内等不完，报告 `joined=false`。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_actor_blocking_its_thread_is_left_to_shutdown_after_the_reserved_join() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_secs(10));
    manager.provide(fabric.clone()).unwrap();
    let settings = ResidentSettings {
        call_timeout: Duration::from_millis(200),
        placement_release_timeout: Duration::from_millis(100),
        deactivate_timeout: Duration::from_millis(100),
        idle_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    };
    manager.register(ResidentPlugin::new(settings)).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    let id = ResidentId::new("room-blocking").unwrap();
    service.of::<Blocking>(id).call(Unit).await.unwrap();

    manager.begin_shutdown();
    let error = manager
        .shutdown()
        .await
        .expect_err("abort 之后没 join 完时停机结果不得是 Ok")
        .to_string();
    assert!(
        error.contains("budget exhausted with 1 active entities (aborted, joined=false)"),
        "{error}"
    );
    fabric.shutdown().await;
}
