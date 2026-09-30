//! 停机结果必须反映收尾是否完成：`deactivate` 被 `deactivate_timeout` 取消或 panic 时
//! 状态可能没落盘，`ResidentPlugin` 的 drain 返回 cleanup error，进程不以干净退出收场。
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

struct Panicking;

impl Resident for Panicking {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.drain-outcome-panicking";
    const KIND: u16 = 41_720;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Panicking) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(async { panic!("deactivate lost its storage connection") })
    }
}

struct Slow;

impl Resident for Slow {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAMESPACE: &'static str = "kxed.resident.tests.drain-outcome-slow";
    const KIND: u16 = 41_721;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Unit>> {
        Box::pin(async { Ok(Slow) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Unit>> {
        Box::pin(async { Ok(Unit) })
    }

    fn deactivate<'a>(&'a mut self, _reason: DeactivateReason) -> ResidentFuture<'a, ()> {
        Box::pin(std::future::pending())
    }
}

inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Panicking::KIND,
        namespace: Panicking::NAMESPACE,
        type_path: concat!(module_path!(), "::Panicking"),
        version: Panicking::VERSION,
        max_call_bytes: Panicking::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Panicking::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Panicking::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Panicking>,
    }
}

inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Slow::KIND,
        namespace: Slow::NAMESPACE,
        type_path: concat!(module_path!(), "::Slow"),
        version: Slow::VERSION,
        max_call_bytes: Slow::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Slow::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Slow::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Slow>,
    }
}

/// 收尾时限远小于 drain 预算：两个实体都在自愿收尾窗口内结束，不经 abort 路径。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn drain_reports_deactivate_that_timed_out_or_panicked() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.set_shutdown_timeout(Duration::from_secs(10));
    manager.provide(fabric.clone()).unwrap();
    let settings = ResidentSettings {
        call_timeout: Duration::from_secs(2),
        deactivate_timeout: Duration::from_millis(100),
        idle_timeout: Duration::ZERO,
        ..ResidentSettings::default()
    };
    manager.register(ResidentPlugin::new(settings)).unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    let id = ResidentId::new("room-outcome").unwrap();
    service
        .of::<Panicking>(id.clone())
        .call(Unit)
        .await
        .unwrap();
    service.of::<Slow>(id).call(Unit).await.unwrap();

    manager.begin_shutdown();
    let error = manager
        .shutdown()
        .await
        .expect_err("收尾没完成时停机结果不得是 Ok")
        .to_string();
    assert!(
        error.contains("2 deactivate calls cancelled at deactivate_timeout or panicked"),
        "{error}"
    );
    assert!(!error.contains("budget exhausted"), "{error}");
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_panic, 1);
    assert_eq!(snapshot.deactivate_forced, 1);
    assert_eq!(service.active(), 0);
    fabric.shutdown().await;
}
