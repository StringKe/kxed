//! `residents.hosting.enabled` 与 Task 执行能力的启动期交叉校验测试；作为独立二进制运行以隔离进程级 `ResidentService` 单例。

use kxed_core::plugin::PluginManager;
use kxed_runtime::fabric::{CountingHandler, FabricHandle, FabricSettings, ProcessCapabilities};
use kxed_runtime::resident::{
    Resident, ResidentCtx, ResidentPlugin, ResidentService, ResidentSettings,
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
    const NAME: &'static str = "kxed.resident.tests.hosting-room";
    const KEY: u64 = 40_310;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Error> {
        Ok(Room)
    }

    async fn handle(&mut self, _call: Ping, _ctx: &ResidentCtx) -> Result<Pong, Error> {
        Ok(Pong)
    }
}

// 提交至少一条实体声明以进入 `ResidentPlugin::start` 的完整放置与启动校验路径。
inventory::submit! {
    kxed_runtime::resident::ResidentRegistration {
        key: Room::KEY,
        name: Room::NAME,
        type_path: concat!(module_path!(), "::Room"),
        max_call_bytes: Room::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Room::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Room::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Room>,
    }
}

fn fast_placement_settings() -> ResidentSettings {
    ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(50),
        placement_lease_duration: Duration::from_millis(200),
        ..ResidentSettings::default()
    }
}

async fn public_only_fabric() -> FabricHandle {
    let mut config = FabricSettings::with_isolated_ephemeral_ports().expect("ephemeral config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    FabricHandle::boot(config, CountingHandler::new())
        .await
        .expect("boot fabric")
}

/// `resident_hosts()` 要求节点具备 `TASK_EXECUTION` 能力；禁用 Task 执行却开启 Resident 托管的配置须在启动期直接报错拒绝。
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
    assert!(!fabric.is_resident_hosting(), "{message}");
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
    assert!(!fabric.is_resident_hosting());

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}
