use super::{EmitOptions, PendingRuntimeEvents, RuntimeEmitError, RuntimeEventEmitter};
use crate::event::codec::decode_payload;
use crate::event::context::{
    DEFAULT_MAX_EVENT_HOPS, EventPropagation, current_event_hop_depth, current_event_propagation,
    within_event_propagation,
};
use crate::event::registry::event_json_from_parts;
use crate::event::{
    Bytes, DeliveryTask, Event, EventCodecRegistration, EventJsonError, EventOn, EventOnOutcome,
    EventPlugin, EventService, OnDelivery, OnFuture, event_json_result,
};
use crate::fabric::{CountingHandler, FabricHandle};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, CallFailure, ExecutionOrigin, FailureClass, within_execution_origin};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

static PING_COUNT: AtomicU32 = AtomicU32::new(0);
static LAST_HOP_ERROR: Mutex<Option<String>> = Mutex::new(None);
static OBSERVED_CORRELATION: Mutex<Option<String>> = Mutex::new(None);

#[derive(Clone, Debug, Deserialize, Serialize)]
struct LoopPing {
    seq: u32,
}

impl Event for LoopPing {
    const NAME: &'static str = "emitter_tests::LoopPing";
}

fn loop_ping_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
    let event = decode_payload::<LoopPing>(bytes).ok_or(EventJsonError::Decode)?;
    event_json_result(LoopPing::NAME, &event)
}

fn loop_ping_on<'a>(
    bytes: Bytes,
    app: &'a AppCtx,
    _task: Option<&'a DeliveryTask>,
) -> OnFuture<'a> {
    Box::pin(async move {
        let Some(event) = decode_payload::<LoopPing>(&bytes) else {
            return EventOnOutcome::DecodeRejected;
        };
        let prop = current_event_propagation();
        if let Some(corr) = prop.correlation_id.as_deref() {
            *OBSERVED_CORRELATION.lock().unwrap() = Some(corr.to_owned());
        }
        PING_COUNT.fetch_add(1, Ordering::Relaxed);
        if let Some(emitter) = RuntimeEventEmitter::from_app(app) {
            if let Err(error) = emitter.emit(LoopPing { seq: event.seq + 1 }).await {
                *LAST_HOP_ERROR.lock().unwrap() = Some(error.code().to_owned());
            }
        }
        EventOnOutcome::Handled
    })
}

crate::event::__inventory::submit! {
    EventCodecRegistration {
        name: LoopPing::NAME,
        explicit: true,
        source: "emitter::tests::LoopPing",
        codec: crate::event::__event_codec(LoopPing::NAME),
        json: loop_ping_json,
    }
}

crate::event::__inventory::submit! {
    EventOn {
        event: LoopPing::NAME,
        handler: "emitter::tests::loop_ping_on",
        delivery: OnDelivery::Once,
        call: loop_ping_on,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plugin_injects_unified_emitter_and_stops_cyclic_event_amplification() {
    PING_COUNT.store(0, Ordering::Relaxed);
    *LAST_HOP_ERROR.lock().unwrap() = None;
    *OBSERVED_CORRELATION.lock().unwrap() = None;

    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let config = kxed_core::ConfigLoader::testing()
        .with_override("event.max_hops", 3)
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide(config).unwrap();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();

    let emitter = manager
        .app_state()
        .require::<RuntimeEventEmitter>()
        .unwrap();
    assert_eq!(emitter.max_hops(), 3);
    assert_eq!(
        manager
            .app_state()
            .require::<EventService>()
            .unwrap()
            .max_hops(),
        3
    );

    emitter
        .emit_with(
            LoopPing { seq: 0 },
            EmitOptions::new()
                .with_correlation_id("corr-loop-1")
                .with_causation_id("cause-root"),
        )
        .await
        .unwrap();

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while LAST_HOP_ERROR.lock().unwrap().is_none() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cyclic handler should hit max_hops limit");

    // 根发射（跳数 0 -> 1）触发第 1 次，继续 1->2、2->3，第 3 次回调内当前跳数为 3 == max_hops 被拦停。
    assert_eq!(PING_COUNT.load(Ordering::Relaxed), 3);
    assert_eq!(
        LAST_HOP_ERROR.lock().unwrap().as_deref(),
        Some("event_max_hops_exceeded")
    );
    assert_eq!(
        OBSERVED_CORRELATION.lock().unwrap().as_deref(),
        Some("corr-loop-1")
    );

    // 验证编码校验工具与未声明事件名返回明确错误。
    let _ = event_json_from_parts(
        &crate::event::__event_codec(LoopPing::NAME),
        &crate::event::payload_bytes(&LoopPing { seq: 1 }).unwrap(),
    )
    .unwrap();
    let undeclared = emitter
        .emit_declared_raw(
            "emitter_tests::NotDeclared",
            Bytes::new(),
            EmitOptions::new(),
        )
        .await
        .unwrap_err();
    assert_eq!(undeclared.code(), "no_route");

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct GuardProbe {
    id: u32,
}

impl Event for GuardProbe {
    const NAME: &'static str = "emitter_tests::GuardProbe";
}

#[tokio::test]
async fn emitter_refuses_every_process_origin_and_deep_hop_context() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let mut manager = PluginManager::new();
    manager.provide(fabric.clone()).unwrap();
    manager.register(EventPlugin::new()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    manager.ready().await.unwrap();

    let emitter = manager
        .app_state()
        .require::<RuntimeEventEmitter>()
        .unwrap();
    assert_eq!(emitter.max_hops(), DEFAULT_MAX_EVENT_HOPS);

    let forbidden = within_execution_origin(ExecutionOrigin::EventHandler, async {
        emitter.emit(GuardProbe { id: 1 }).await
    })
    .await
    .unwrap_err();
    assert!(matches!(
        forbidden,
        RuntimeEmitError::ForbiddenOrigin {
            event: GuardProbe::NAME
        }
    ));
    assert_eq!(forbidden.code(), "task_origin_forbidden");
    assert_eq!(forbidden.class(), FailureClass::Settled);

    let deep = EventPropagation::root()
        .next_hop("a")
        .next_hop("b")
        .next_hop("c");
    let blocked = within_event_propagation(deep, async {
        assert_eq!(current_event_hop_depth(), 3);
        emitter
            .emit_with(GuardProbe { id: 2 }, EmitOptions::new().with_max_hops(3))
            .await
    })
    .await
    .unwrap_err();
    assert!(matches!(
        blocked,
        RuntimeEmitError::MaxHopsExceeded {
            event: GuardProbe::NAME,
            depth: 3,
            limit: 3,
        }
    ));
    assert_eq!(blocked.code(), "event_max_hops_exceeded");
    assert!(!blocked.may_have_executed());

    let mut pending = PendingRuntimeEvents::new();
    assert!(pending.is_empty());
    pending
        .push(
            &GuardProbe { id: 9 },
            EmitOptions::new()
                .with_correlation_id("corr-pending")
                .with_delivery(super::RuntimeDeliveryMode::LocalOnly),
        )
        .unwrap();
    pending
        .push(
            &GuardProbe { id: 10 },
            EmitOptions::new().with_delivery(super::RuntimeDeliveryMode::Broadcast),
        )
        .unwrap();
    assert_eq!(pending.len(), 2);
    let flushed = within_event_propagation(
        EventPropagation::root().next_hop("x").next_hop("y"),
        async { emitter.flush_pending(pending).await },
    )
    .await;
    assert!(flushed.is_ok());

    manager.shutdown().await.unwrap();
    fabric.shutdown().await;
}

#[cfg(feature = "task-sqlite")]
mod durable_tests {
    use super::*;
    use crate::task::storage::{BeginWrite, SqlTaskStore};
    use crate::task::{TaskPlugin, TaskSettings};
    use kxed_core::audit::ActorIdKind;
    use sea_orm::{ConnectOptions, Database};
    use std::sync::Arc;

    static UNIFIED_LOCAL_RAN: AtomicU32 = AtomicU32::new(0);
    static UNIFIED_DURABLE_RAN: AtomicU32 = AtomicU32::new(0);

    #[derive(Clone, Debug, Deserialize, Serialize)]
    struct UnifiedMixed {
        tag: u32,
    }

    impl Event for UnifiedMixed {
        const NAME: &'static str = "emitter_tests::UnifiedMixed";
    }

    fn unified_mixed_json(bytes: &[u8]) -> Result<Bytes, EventJsonError> {
        let event = decode_payload::<UnifiedMixed>(bytes).ok_or(EventJsonError::Decode)?;
        event_json_result(UnifiedMixed::NAME, &event)
    }

    fn unified_local_on<'a>(
        _bytes: Bytes,
        _app: &'a AppCtx,
        _task: Option<&'a DeliveryTask>,
    ) -> OnFuture<'a> {
        Box::pin(async {
            UNIFIED_LOCAL_RAN.fetch_add(1, Ordering::Relaxed);
            EventOnOutcome::Handled
        })
    }

    fn unified_durable_on<'a>(
        _bytes: Bytes,
        _app: &'a AppCtx,
        _task: Option<&'a DeliveryTask>,
    ) -> OnFuture<'a> {
        Box::pin(async {
            UNIFIED_DURABLE_RAN.fetch_add(1, Ordering::Relaxed);
            EventOnOutcome::Handled
        })
    }

    crate::event::__inventory::submit! {
        EventCodecRegistration {
            name: UnifiedMixed::NAME,
            explicit: true,
            source: "emitter::tests::UnifiedMixed",
            codec: crate::event::__event_codec(UnifiedMixed::NAME),
            json: unified_mixed_json,
        }
    }

    crate::event::__inventory::submit! {
        EventOn {
            event: UnifiedMixed::NAME,
            handler: "emitter::tests::unified_local_on",
            delivery: OnDelivery::Once,
            call: unified_local_on,
        }
    }

    crate::event::__inventory::submit! {
        EventOn {
            event: UnifiedMixed::NAME,
            handler: "emitter::tests::unified_durable_on",
            delivery: OnDelivery::Durable,
            call: unified_durable_on,
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unified_emitter_delivers_local_durable_and_transactional_within() {
        UNIFIED_LOCAL_RAN.store(0, Ordering::Relaxed);
        UNIFIED_DURABLE_RAN.store(0, Ordering::Relaxed);

        let dir = tempfile::tempdir().unwrap();
        let url = format!(
            "sqlite://{}?mode=rwc",
            dir.path().join("events.db").display()
        );
        let mut options = ConnectOptions::new(url);
        options.max_connections(4).sqlx_logging(false);
        let db = Database::connect(options).await.unwrap();
        SqlTaskStore::migrate(&db, ActorIdKind::BigInt)
            .await
            .unwrap();
        let store = SqlTaskStore::new(db.clone(), "default", ActorIdKind::BigInt)
            .await
            .unwrap();

        let fabric = FabricHandle::local_only(CountingHandler::new()).await;
        let mut manager = PluginManager::new();
        manager.provide(fabric.clone()).unwrap();
        manager.register(EventPlugin::new()).unwrap();
        manager
            .register(TaskPlugin::new(TaskSettings::default()).with_storage(Arc::new(store)))
            .unwrap();
        manager.build().unwrap();
        manager.start().await.unwrap();
        manager.ready().await.unwrap();

        let emitter = manager
            .app_state()
            .require::<RuntimeEventEmitter>()
            .unwrap();
        let event_service = manager.app_state().require::<EventService>().unwrap();

        // 1. 直接经统一发射器发布混合事件：本机与 durable 订阅者均须执行且不计 durable_skip。
        emitter
            .emit_with(UnifiedMixed { tag: 1 }, EmitOptions::new().with_key("k-1"))
            .await
            .unwrap();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while UNIFIED_LOCAL_RAN.load(Ordering::Relaxed) < 1
                || UNIFIED_DURABLE_RAN.load(Ordering::Relaxed) < 1
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("both local and durable subscribers should run");
        assert_eq!(event_service.metrics_snapshot().durable_skip_total, 0);

        // 2. 事务内发射并在回滚时完全撤销，不触发任何订阅者。
        let tx = db.begin_write().await.unwrap();
        emitter
            .emit_within(
                UnifiedMixed { tag: 2 },
                &tx,
                EmitOptions::new().with_key("k-rb"),
            )
            .await
            .unwrap();
        tx.rollback().await.unwrap();

        // 3. 事务内发射并在提交后同时触发 durable 与 AFTER_COMMIT 本机订阅者。
        let tx = db.begin_write().await.unwrap();
        emitter
            .emit_within(
                UnifiedMixed { tag: 3 },
                &tx,
                EmitOptions::new().with_key("k-ok"),
            )
            .await
            .unwrap();
        tx.commit().await.unwrap();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while UNIFIED_LOCAL_RAN.load(Ordering::Relaxed) < 2
                || UNIFIED_DURABLE_RAN.load(Ordering::Relaxed) < 2
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("committed transactional emit should run both subscribers");
        assert_eq!(UNIFIED_LOCAL_RAN.load(Ordering::Relaxed), 2);
        assert_eq!(UNIFIED_DURABLE_RAN.load(Ordering::Relaxed), 2);

        // 4. 经 kxed_core::event_bus::PluginEventBus SPI 发射声明事件：同样触发本机与 durable 订阅者。
        let bus = kxed_core::event_bus::PluginEventBus::from_state(&manager.app_state())
            .expect("EventPlugin must inject PluginEventBus");
        bus.emit(UnifiedMixed::NAME, &UnifiedMixed { tag: 4 })
            .await
            .unwrap();
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
            while UNIFIED_LOCAL_RAN.load(Ordering::Relaxed) < 3
                || UNIFIED_DURABLE_RAN.load(Ordering::Relaxed) < 3
            {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("PluginEventBus emit should run both local and durable subscribers");
        assert_eq!(UNIFIED_LOCAL_RAN.load(Ordering::Relaxed), 3);
        assert_eq!(UNIFIED_DURABLE_RAN.load(Ordering::Relaxed), 3);
        // 未声明 `#[event]` 的动态插件事件放行，但超跳数信封必须被拦截。
        bus.emit_json("plugin.dynamic.ping", serde_json::json!({"ok": true}))
            .await
            .unwrap();
        let over_hops =
            kxed_core::event_bus::EventEnvelope::new("plugin.dynamic.loop", serde_json::json!({}))
                .unwrap()
                .with_meta(kxed_core::event_bus::EventMeta::new().with_hop_count(9));
        assert!(matches!(
            bus.emit_envelope(over_hops).await,
            Err(kxed_core::event_bus::EventEmitError::HopLimitExceeded { .. })
        ));

        manager.shutdown().await.unwrap();
        fabric.shutdown().await;
    }
}
