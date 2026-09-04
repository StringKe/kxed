//! `residents.hosting.enabled` 与 Task 执行面的启动期交叉校验。放在独立的
//! 集成测试二进制里：`install_active` 是进程级单例，与 `placement.rs` 的放置
//! 用例同进程并行会互相抢占那个槽位。

use kxed_core::plugin::PluginManager;
use kxed_fabric::{CountingHandler, FabricConfig, FabricHandle, NodeCapabilities};
use kxed_resident::{
    Resident, ResidentCtx, ResidentFuture, ResidentPlugin, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Ping;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Pong;

type Error = String;

struct Room;

impl Resident for Room {
    type Call = Ping;
    type Reply = Pong;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.hosting-room";
    const KIND: u16 = 40_310;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Room) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Ping,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Pong, Error>> {
        Box::pin(async move { Ok(Pong) })
    }
}

// 有声明才会走 `ResidentPlugin::start` 的完整放置路径；空 inventory 时
// plugin 直接返回，交叉校验根本不会执行。
inventory::submit! {
    kxed_resident::ResidentDecl {
        kind: Room::KIND,
        namespace: Room::NAMESPACE,
        type_path: concat!(module_path!(), "::Room"),
        version: Room::VERSION,
        max_call_bytes: Room::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Room::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Room::IDLE_TIMEOUT,
        erased: kxed_resident::erased_resident::<Room>,
    }
}

fn fast_placement_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_millis(200),
        ..ResidentSettings::default()
    }
}

async fn public_only_fabric() -> FabricHandle {
    let mut config = FabricConfig::with_ephemeral_ports().expect("ephemeral config");
    config.capabilities = NodeCapabilities::PUBLIC_CONNECTIONS;
    FabricHandle::boot(config, CountingHandler::new())
        .await
        .expect("boot fabric")
}

/// `resident_hosts()` 把 `TASK_EXECUTION` 当作候选资格的前置条件，因此关掉
/// Task 执行面却仍宣称 hosting 的进程永远进不了自己的候选集，本机调用恒
/// `Unavailable`；这种部署必须在启动期就失败，而不是运行期静默不可用。
#[tokio::test]
async fn hosting_without_task_execution_is_rejected_at_startup() {
    let fabric = public_only_fabric().await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(fast_placement_settings()))
        .unwrap();
    let error = manager.boot().await.expect_err("hosting must fail closed");
    let message = error.to_string();
    assert!(message.contains("residents.hosting.enabled"), "{message}");
    assert!(message.contains("tasks.execution"), "{message}");
    assert!(!fabric.resident_hosting(), "{message}");
    assert!(
        manager.app_state().require::<ResidentService>().is_err(),
        "fail-closed 的进程不得留下可用的 ResidentService"
    );

    manager.begin_shutdown();
    let _ = manager.shutdown().await;
    fabric.shutdown().await;
}

/// hosting 关掉之后同一个进程仍然可以启动：它只是不做 owner，路由到别的成员。
#[tokio::test]
async fn a_non_hosting_process_still_starts_without_task_execution() {
    let fabric = public_only_fabric().await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager
        .register(ResidentPlugin::new(ResidentSettings {
            hosting_enabled: false,
            ..fast_placement_settings()
        }))
        .unwrap();
    manager.boot().await.expect("a non-hosting process starts");
    assert!(!fabric.resident_hosting());

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}
