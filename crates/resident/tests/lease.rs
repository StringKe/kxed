//! 租约失效后的回收合同：degraded 持续超过 lease_ttl 时，别的进程可能已经接管，
//! 进程内残留的实例不能在续约后继续以 owner 身份服务；视图恢复后先把它们全部
//! 以 Relocated 停用，之后的调用是一次全新的激活。单独成文件：每个进程只能安装一个 `ResidentService`。

use kxed_core::plugin::PluginManager;
use kxed_fabric::{CountingHandler, FabricHandle};
use kxed_resident::{
    Resident, ResidentCallError, ResidentCtx, ResidentFuture, ResidentId, ResidentPlugin,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Call {
    Increment,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Reply {
    Count(u64),
}

struct Counter {
    count: u64,
}

impl Resident for Counter {
    type Call = Call;
    type Reply = Reply;
    type Error = String;
    const NAMESPACE: &'static str = "kxed.resident.tests.lease-counter";
    const KIND: u16 = 40_320;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(Counter { count: 0 }) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Reply, String>> {
        Box::pin(async move {
            self.count += 1;
            Ok(Reply::Count(self.count))
        })
    }
}

inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Counter::KIND,
        namespace: Counter::NAMESPACE,
        type_path: concat!(module_path!(), "::Counter"),
        version: Counter::VERSION,
        max_call_bytes: Counter::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Counter::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Counter::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Counter>,
    }
}

async fn wait_until(mut predicate: impl FnMut() -> bool) {
    tokio::time::timeout(Duration::from_secs(2), async {
        while !predicate() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("placement watch loop reached its deadline");
}

#[tokio::test]
async fn lease_lapse_tears_down_every_active_entity_before_the_process_serves_again() {
    let settings = ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_millis(200),
        ..ResidentSettings::default()
    };
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(settings.clone()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    let counter = service.of::<Counter>(ResidentId::new("room-1").unwrap());
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));

    // degraded 持续超过 lease_ttl：租约失效。失效本身不杀实例，那是视图恢复时的事。
    fabric.set_resident_hosting(false);
    wait_until(|| service.placement_metrics_snapshot().degraded).await;
    tokio::time::sleep(settings.placement_lease_ttl * 2).await;
    assert_eq!(service.metrics_snapshot().deactivate_relocated, 0);
    assert_eq!(service.active(), 1);

    // 视图恢复：续约前先把残留实例全部停用；停用完成前的调用一律 Unavailable。
    fabric.set_resident_hosting(true);
    wait_until(|| service.placement_metrics_snapshot().lease_teardown_total == 1).await;
    wait_until(|| service.metrics_snapshot().deactivate_relocated == 1 && service.active() == 0)
        .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let reply = loop {
        match counter.call(Call::Increment).await {
            Err(ResidentCallError::Unavailable) if tokio::time::Instant::now() < deadline => {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            other => break other,
        }
    };
    assert_eq!(
        reply,
        Ok(Reply::Count(1)),
        "续约后的调用必须来自全新激活的实例"
    );
    assert_eq!(service.metrics_snapshot().activate_ok, 2);
    assert_eq!(service.placement_metrics_snapshot().lease_teardown_total, 1);

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}
