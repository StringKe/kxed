//! 「获得归属即重建」的业务侧驱动面：框架不保存实体清单，只给出归属变化的唤醒
//! 点与单个 key 的只读归属查询。放在独立的集成测试二进制里，`install_active`
//! 是进程级单例，与其他放置用例同进程并行会互相抢占那个槽位。

use kxed_core::plugin::PluginManager;
use kxed_fabric::{CountingHandler, FabricHandle};
use kxed_resident::{
    Resident, ResidentCtx, ResidentError, ResidentFuture, ResidentId, ResidentPlugin,
    ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;
use support::wait_until;

mod support;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

type Error = String;

struct Account;

impl Resident for Account {
    type Call = Unit;
    type Reply = Unit;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.directory-account";
    const KIND: u16 = 40_900;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Account) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Unit,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Unit, Error>> {
        Box::pin(async move { Ok(Unit) })
    }
}

// 有声明才会走 `ResidentPlugin::start` 的完整放置路径，watch loop 也才会 spawn。
inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Account::KIND,
        namespace: Account::NAMESPACE,
        type_path: concat!(module_path!(), "::Account"),
        version: Account::VERSION,
        max_call_bytes: Account::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Account::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Account::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Account>,
    }
}

fn fast_placement_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_millis(200),
        ..ResidentSettings::default()
    }
}

/// 业务的重建循环需要两样东西：一个「归属可能变了」的唤醒点，和一个不会顺手把
/// 实体激活起来的归属查询。视图不可用时查询必须报 `Unavailable`——「不知道」与
/// 「确定不归我」对账号类业务是完全不同的结论。
#[tokio::test]
async fn a_placement_change_wakes_the_subscriber_and_ownership_queries_never_activate() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    fabric.set_resident_hosting(true);
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(fast_placement_settings()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    wait_until(
        || !service.placement_metrics_snapshot().degraded,
        Duration::from_secs(5),
        "placement ready",
    )
    .await;

    let account = service.of::<Account>(ResidentId::new("account-1").unwrap());
    assert_eq!(account.owned_locally(), Ok(true));
    assert_eq!(service.active(), 0, "归属查询不得触发冷激活");
    assert_eq!(service.metrics_snapshot().activate_ok, 0);

    let mut placement = service.subscribe_placement();
    let before = placement.epoch();
    let stable = tokio::time::timeout(Duration::from_millis(500), placement.changed()).await;
    assert!(
        stable.is_err(),
        "视图稳定期间的 lease_tick 重算不得唤醒订阅者"
    );
    assert_eq!(placement.epoch(), before);
    fabric.set_resident_hosting(false);
    tokio::time::timeout(Duration::from_secs(5), async {
        while placement.epoch() <= before {
            placement
                .changed()
                .await
                .expect("placement publisher alive");
        }
    })
    .await
    .expect("视图变化必须唤醒订阅者并推进 epoch");

    wait_until(
        || service.placement_metrics_snapshot().degraded,
        Duration::from_secs(5),
        "placement degraded",
    )
    .await;
    assert_eq!(account.owned_locally(), Err(ResidentError::Unavailable));

    // 订阅循环自己持有 service：关闭信号只能来自 drain 与 shutdown，不能等 service 被 drop。
    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    let closed = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Err(error) = placement.changed().await {
                return error;
            }
        }
    })
    .await
    .expect("service 仍被持有时 shutdown 也必须让订阅返回 Err");
    assert_eq!(closed, ResidentError::Closed);
    assert_eq!(
        service.subscribe_placement().changed().await,
        Err(ResidentError::Closed)
    );
    fabric.shutdown().await;
}
