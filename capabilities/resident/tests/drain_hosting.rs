//! 经 `ResidentPlugin` 的 drain 顺序验证已激活实体的服务窗口。独立测试二进制：
//! `install_active` 是进程级单例，与其他走 plugin 启动的用例同进程并行会互相抢占。

use kxed_core::plugin::{Plugin, PluginDependencies, PluginDrain, PluginFuture, PluginManager};
use kxed_fabric::{CountingHandler, FabricConfig, FabricHandle};
use kxed_resident::{
    Resident, ResidentCtx, ResidentFuture, ResidentId, ResidentPlugin, ResidentService,
    ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Ping;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Pong;

struct Room;

impl Resident for Room {
    type Call = Ping;
    type Reply = Pong;
    type Error = String;
    const NAMESPACE: &'static str = "kxed.resident.tests.drain-hosting-room";
    const KIND: u16 = 40_320;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, String>> {
        Box::pin(async { Ok(Room) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Ping,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Pong, String>> {
        Box::pin(async move { Ok(Pong) })
    }
}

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

fn room(service: &Arc<ResidentService>) -> kxed_resident::ResidentRef<Room> {
    service.of::<Room>(ResidentId::new("room-draining").unwrap())
}

struct DrainCaller {
    reply: Arc<Mutex<Option<Result<Pong, String>>>>,
}

impl Plugin for DrainCaller {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<ResidentPlugin>();
    }

    fn drain<'a>(&'a mut self, ctx: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            let service = ctx.require_state::<ResidentService>()?;
            // 超过数个 lease_tick：本机若在 begin_drain 时退出候选集，视图此时已 degraded。
            tokio::time::sleep(Duration::from_millis(250)).await;
            let reply = room(&service)
                .call(Ping)
                .await
                .map_err(|error| format!("{error:?}"));
            *self.reply.lock().unwrap() = Some(reply);
            Ok(())
        })
    }
}

/// 依赖 Resident 的 plugin 先于它 drain；这段时间里已激活实体必须继续服务。
#[tokio::test]
async fn active_entities_keep_serving_until_the_resident_drain_begins() {
    let fabric = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let reply = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let settings = ResidentSettings {
        placement_lease_tick: Duration::from_millis(50),
        placement_lease_ttl: Duration::from_millis(200),
        ..ResidentSettings::default()
    };
    manager.register(ResidentPlugin::new(settings)).unwrap();
    manager
        .register(DrainCaller {
            reply: reply.clone(),
        })
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<ResidentService>().unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while room(&service).call(Ping).await.is_err() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "placement never became ready"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
    assert_eq!(reply.lock().unwrap().take().unwrap(), Ok(Pong));
    fabric.shutdown().await;
}
