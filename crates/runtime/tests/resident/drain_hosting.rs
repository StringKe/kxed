//! 经 `ResidentPlugin` 的 drain 顺序验证已激活实体的服务窗口。独立测试二进制：`install_active` 是进程级单例，与其他走 plugin 启动的用例同进程并行会互相抢占。

use futures_util::FutureExt;
use kxed_core::plugin::{
    Plugin, PluginDeclaration, PluginError, PluginManager, PluginResult, PluginRun, PluginStop,
};
use kxed_core::testing::EVENT_LIMIT;
use kxed_runtime::fabric::{CountingHandler, FabricHandle, FabricSettings};
use kxed_runtime::resident::{
    Resident, ResidentCtx, ResidentId, ResidentPlugin, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Ping;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Pong;

struct Room;

impl Resident for Room {
    type Call = Ping;
    type Reply = Pong;
    type Error = String;
    const NAME: &'static str = "kxed.resident.tests.drain-hosting-room";
    const KEY: u64 = 40_320;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, String> {
        if let Some(probe) = ctx.as_ref().state::<StartupProbe>() {
            probe.activated.fetch_add(1, Ordering::SeqCst);
        }
        Ok(Room)
    }

    async fn handle(&mut self, _call: Ping, ctx: &ResidentCtx) -> Result<Pong, String> {
        if let Some(probe) = ctx.as_ref().state::<StartupProbe>() {
            probe.handled.fetch_add(1, Ordering::SeqCst);
            probe.handled_signal.notify_one();
        }
        Ok(Pong)
    }
}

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

fn room(service: &Arc<ResidentService>) -> kxed_runtime::resident::ResidentRef<Room> {
    service.resident::<Room>(ResidentId::new("room-draining").unwrap())
}

struct DrainCaller {
    reply: Arc<Mutex<Option<Result<Pong, String>>>>,
}

impl Plugin for DrainCaller {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<ResidentPlugin>();
    }

    async fn drain(&mut self, ctx: PluginStop) -> PluginResult {
        let service = ctx.require_state::<ResidentService>()?;
        // 超过数个 lease_renew_interval：本机若在 begin_drain 时退出候选集，视图此时已 degraded。
        tokio::time::sleep(Duration::from_millis(250)).await;
        let reply = room(&service)
            .call(Ping)
            .await
            .map_err(|error| format!("{error:?}"));
        *self.reply.lock().unwrap() = Some(reply);
        Ok(())
    }
}

/// 依赖 Resident 的 plugin 先于它 drain；这段时间里已激活实体必须继续服务。
#[tokio::test]
async fn active_entities_keep_serving_until_the_resident_drain_begins() {
    let fabric = FabricHandle::boot(
        FabricSettings::with_isolated_ephemeral_ports().unwrap(),
        CountingHandler::new(),
    )
    .await
    .unwrap();
    let reply = Arc::new(Mutex::new(None));
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    let settings = ResidentSettings {
        placement_lease_renew_interval: Duration::from_millis(50),
        placement_lease_duration: Duration::from_millis(200),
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
    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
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

#[derive(Default)]
struct StartupProbe {
    activated: AtomicUsize,
    handled: AtomicUsize,
    handled_signal: Notify,
    sent: Mutex<Option<Result<(), kxed_runtime::resident::ResidentCallError<String>>>>,
}

struct FailedStartup;

impl Plugin for FailedStartup {
    fn declare(&self, dependencies: &mut PluginDeclaration) {
        dependencies.require::<ResidentPlugin>();
    }

    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let service = ctx.require_state::<ResidentService>()?;
        let probe = ctx.require_state::<StartupProbe>()?;
        let activation = ctx.activation();
        ctx.spawn("fail-after-resident-notify", async move {
            assert!(!activation.is_active());
            let outcome = room(&service).notify(Ping).now_or_never();
            *probe.sent.lock().unwrap() = outcome;
            Err(PluginError::message("injected startup failure"))
        })
    }

    async fn begin_drain(&mut self, ctx: PluginStop) -> PluginResult {
        let probe = ctx.require_state::<StartupProbe>()?;
        let queued = matches!(*probe.sent.lock().unwrap(), Some(Ok(())));
        if queued {
            probe.handled_signal.notified().await;
        }
        Ok(())
    }
}

#[tokio::test]
async fn failed_boot_never_executes_resident_callbacks_before_activation() {
    tokio::time::timeout(EVENT_LIMIT, async {
        let fabric = FabricHandle::local_only(CountingHandler::new()).await;
        let mut manager = PluginManager::new();
        manager.provide(fabric.clone()).unwrap();
        let probe = manager.provide(StartupProbe::default()).unwrap();
        manager.register(ResidentPlugin::default()).unwrap();
        manager.register(FailedStartup).unwrap();
        let error = manager
            .boot()
            .await
            .expect_err("injected service failure must reject boot");
        fabric.shutdown().await;
        assert!(
            error.to_string().contains("injected startup failure"),
            "{error}"
        );
        assert_eq!(
            probe.activated.load(Ordering::SeqCst),
            0,
            "activate ran before graph activation"
        );
        assert_eq!(
            probe.handled.load(Ordering::SeqCst),
            0,
            "handle ran before graph activation"
        );
        assert_eq!(
            probe.sent.lock().unwrap().take(),
            Some(Err(kxed_runtime::resident::ResidentCallError::Unavailable))
        );
    })
    .await
    .expect("failed boot must finish its rollback");
}
