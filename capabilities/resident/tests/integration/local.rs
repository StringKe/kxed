//! N=1 本地 runtime 的行为合同：冷激活、同实体串行、idle 回收、stop 幂
//! 等、supersede 结局、TooLarge 上限、容量耗尽、构造期设置校验、fence 跨激活不同、无声明
//! 时 plugin 空转，全部经公开 API 与真实运行证据验证；本文件不提交任何 `ResidentDecl`，inventory 在这里始终为空。

use kxed_core::plugin::{AppState, PluginManager};
use kxed_resident::{
    Resident, ResidentCallError, ResidentCallRetry, ResidentCtx, ResidentFuture, ResidentId,
    ResidentPlugin, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;

use crate::support::wait_until;

const WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Call {
    Increment,
    Fail,
    PanicNow,
    SupersedeSlow,
    WhichFence,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Reply {
    Count(u64),
    Ack,
    Fence(u64),
}

type Error = String;

struct Counter {
    count: u64,
    fence: u64,
}

impl Resident for Counter {
    type Call = Call;
    type Reply = Reply;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.counter";
    const KIND: u16 = 40_200;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::from_millis(150);

    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async move {
            Ok(Counter {
                count: 0,
                fence: ctx.fence(),
            })
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: Call,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Reply, Error>> {
        Box::pin(async move {
            match call {
                Call::Increment => {
                    self.count += 1;
                    Ok(Reply::Count(self.count))
                }
                Call::Fail => Err("business failure".to_string()),
                Call::PanicNow => panic!("resident handler intentionally panicked"),
                Call::SupersedeSlow => {
                    ctx.supersede();
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    Ok(Reply::Ack)
                }
                Call::WhichFence => Ok(Reply::Fence(self.fence)),
            }
        })
    }
}

struct LongLived {
    count: u64,
}

impl Resident for LongLived {
    type Call = Call;
    type Reply = Reply;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.long-lived";
    const KIND: u16 = 40_201;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(LongLived { count: 0 }) })
    }

    fn handle<'a>(
        &'a mut self,
        call: Call,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Reply, Error>> {
        Box::pin(async move {
            self.count += 1;
            let _ = call;
            Ok(Reply::Count(self.count))
        })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct TinyCall(Vec<u8>);

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct TinyReply(Vec<u8>);

struct Tiny;

impl Resident for Tiny {
    type Call = TinyCall;
    type Reply = TinyReply;
    type Error = Error;
    const NAMESPACE: &'static str = "kxed.resident.tests.tiny";
    const KIND: u16 = 40_202;
    const VERSION: u32 = 1;
    const MAX_ENCODED_CALL_BYTES: usize = 4;
    const MAX_ENCODED_REPLY_BYTES: usize = 4;
    const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, Error>> {
        Box::pin(async { Ok(Tiny) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: TinyCall,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<TinyReply, Error>> {
        Box::pin(async move { Ok(TinyReply(vec![0u8; 32])) })
    }
}

fn fresh_service() -> Arc<ResidentService> {
    Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap())
}

#[tokio::test]
async fn cold_activation_creates_a_fresh_instance_and_counts_it_active() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("cold-1").unwrap());
    assert_eq!(service.active(), 0);
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));
    assert_eq!(service.active(), 1);
    assert_eq!(service.metrics_snapshot().activate_ok, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_calls_to_the_same_entity_execute_strictly_one_at_a_time() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("serial-1").unwrap());
    let mut handles = Vec::new();
    for _ in 0..24 {
        let counter = counter.clone();
        handles.push(tokio::spawn(
            async move { counter.call(Call::Increment).await },
        ));
    }
    let mut values: Vec<u64> = Vec::new();
    for handle in handles {
        match handle.await.unwrap().unwrap() {
            Reply::Count(value) => values.push(value),
            other => panic!("unexpected reply {other:?}"),
        }
    }
    values.sort_unstable();
    assert_eq!(values, (1..=24).collect::<Vec<_>>());
}

#[tokio::test]
async fn idle_timeout_deactivates_and_the_next_call_cold_reactivates() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("idle-1").unwrap());
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));
    assert_eq!(service.active(), 1);
    wait_until(|| service.active() == 0, WAIT, "deactivation").await;
    assert_eq!(service.metrics_snapshot().deactivate_idle, 1);
    assert_eq!(service.metrics_snapshot().activate_ok, 1);
    // 计数从 0 重新累加到 1（而不是延续到 2），证明这是一次全新激活，不是
    // 复用了 idle 之前的内存状态。
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));
    assert_eq!(service.metrics_snapshot().activate_ok, 2);
}

#[tokio::test]
async fn stop_is_idempotent_and_only_reports_true_once() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("stop-1").unwrap());
    assert_eq!(counter.stop().await, Ok(false));
    counter.call(Call::Increment).await.unwrap();
    assert_eq!(service.active(), 1);
    assert_eq!(counter.stop().await, Ok(true));
    wait_until(|| service.active() == 0, WAIT, "deactivation").await;
    assert_eq!(counter.stop().await, Ok(false));
    assert_eq!(service.metrics_snapshot().deactivate_stopped, 1);
}

#[tokio::test]
async fn supersede_deactivates_and_queued_calls_get_superseded() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("supersede-1").unwrap());
    let first = counter.clone();
    let slow = tokio::spawn(async move { first.call(Call::SupersedeSlow).await });
    wait_until(|| service.active() == 1, WAIT, "activation").await;
    let queued = counter.call(Call::Increment).await;
    assert_eq!(slow.await.unwrap(), Ok(Reply::Ack));
    assert_eq!(queued, Err(ResidentCallError::Superseded));
    wait_until(|| service.active() == 0, WAIT, "deactivation").await;
    assert_eq!(service.metrics_snapshot().deactivate_superseded, 1);
    assert_eq!(service.metrics_snapshot().call_superseded, 1);
}

#[tokio::test]
async fn oversized_call_is_rejected_locally_without_activating_the_owner() {
    let service = fresh_service();
    let tiny = service.of::<Tiny>(ResidentId::new("tiny-call").unwrap());
    let oversized = TinyCall(vec![0u8; 64]);
    assert_eq!(tiny.call(oversized).await, Err(ResidentCallError::TooLarge));
    assert_eq!(service.active(), 0);
}

#[tokio::test]
async fn oversized_reply_after_the_handler_ran_is_undeliverable_not_too_large() {
    let service = fresh_service();
    let tiny = service.of::<Tiny>(ResidentId::new("tiny-reply").unwrap());
    assert_eq!(
        tiny.call(TinyCall(Vec::new())).await,
        Err(ResidentCallError::ReplyUndeliverable)
    );
    assert_eq!(service.active(), 1);
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.call_reply_undeliverable, 1);
    assert_eq!(snapshot.call_too_large, 0);
    assert_eq!(snapshot.handle_call_too_large, 1);
}

#[tokio::test]
async fn instance_capacity_exhaustion_rejects_the_second_cold_activation() {
    let settings = ResidentSettings {
        capacity_instances: 1,
        // 关掉框架重试：容量拒绝要数的是一次真实拒绝，不是重试次数。
        call_retry: ResidentCallRetry {
            attempts: 1,
            ..ResidentCallRetry::default()
        },
        ..ResidentSettings::default()
    };
    let service = Arc::new(ResidentService::new(settings, AppState::default()).unwrap());
    let first = service.of::<LongLived>(ResidentId::new("cap-a").unwrap());
    let second = service.of::<LongLived>(ResidentId::new("cap-b").unwrap());
    assert_eq!(first.call(Call::Increment).await, Ok(Reply::Count(1)));
    assert_eq!(
        second.call(Call::Increment).await,
        Err(ResidentCallError::Busy)
    );
    assert_eq!(service.metrics_snapshot().activate_reject_capacity, 1);
}

#[test]
fn service_construction_rejects_out_of_range_settings() {
    let settings = ResidentSettings {
        capacity_mailbox: 0,
        ..ResidentSettings::default()
    };
    let error = ResidentService::new(settings, AppState::default()).err();
    assert_eq!(error.map(|error| error.field), Some("capacity_mailbox"));
}

#[tokio::test]
async fn fence_differs_across_activations_of_the_same_entity() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("fence-1").unwrap());
    let Reply::Fence(first_fence) = counter.call(Call::WhichFence).await.unwrap() else {
        panic!("expected a Fence reply");
    };
    assert_eq!(counter.stop().await, Ok(true));
    wait_until(|| service.active() == 0, WAIT, "deactivation").await;
    let Reply::Fence(second_fence) = counter.call(Call::WhichFence).await.unwrap() else {
        panic!("expected a Fence reply");
    };
    assert!(second_fence > first_fence);
    assert_ne!(first_fence >> 32, 0);
}

#[tokio::test]
async fn business_error_and_panic_are_reported_without_corrupting_later_activations() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("errors-1").unwrap());
    assert_eq!(
        counter.call(Call::Fail).await,
        Err(ResidentCallError::Business("business failure".to_string()))
    );
    assert_eq!(
        counter.call(Call::PanicNow).await,
        Err(ResidentCallError::Panic)
    );
    assert_eq!(service.metrics_snapshot().call_panic, 1);
    wait_until(|| service.active() == 0, WAIT, "deactivation").await;
    assert_eq!(counter.call(Call::Increment).await, Ok(Reply::Count(1)));
}

#[tokio::test]
async fn plugin_without_declarations_never_provides_a_service() {
    let mut manager = PluginManager::new();
    manager.register(ResidentPlugin::default()).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    assert!(manager.app_state().get::<ResidentService>().is_none());
    manager.ready().await.unwrap();
    manager.begin_shutdown();
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn drain_deactivates_active_entities_with_shutdown_reason_and_is_idempotent() {
    let service = fresh_service();
    let counter = service.of::<Counter>(ResidentId::new("shutdown-1").unwrap());
    counter.call(Call::Increment).await.unwrap();
    assert_eq!(service.active(), 1);
    service.drain();
    assert!(service.is_closed());
    wait_until(|| service.active() == 0, WAIT, "deactivation").await;
    assert_eq!(service.metrics_snapshot().deactivate_shutdown, 1);
    service.shutdown();
    assert_eq!(service.metrics_snapshot().deactivate_shutdown, 1);
    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::Closed)
    );
}
