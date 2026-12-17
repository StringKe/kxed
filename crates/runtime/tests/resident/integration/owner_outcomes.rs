//! owner 侧可观测性合同：`handle`、`activate`、`deactivate` 的失败在执行进程上记录指标与日志，panic 仅记录源码位置而不经进程 hook 泄露载荷。
//! 远端调用方仅收到分类后的错误，`notify` 不向调用方回传执行期错误。

use kxed_core::plugin::AppState;
use kxed_runtime::resident::{
    DeactivateReason, Resident, ResidentCallError, ResidentCtx, ResidentId, ResidentService,
    ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};

use crate::support::wait_until;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
enum Step {
    Succeed,
    Fail,
    Panic,
    Hang,
}

/// `refuse` 实体激活失败；其余实体的 `deactivate` 永不返回，由 `deactivate_timeout` 强制取消。
struct Probe;

impl Resident for Probe {
    type Call = Step;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.owner-outcomes";
    const KEY: u64 = 41_700;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Unit> {
        if ctx.id().as_str() == "refuse" {
            Err(Unit)
        } else {
            Ok(Probe)
        }
    }

    async fn handle(&mut self, step: Step, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        match step {
            Step::Succeed => Ok(Unit),
            Step::Fail => Err(Unit),
            Step::Panic => panic!("probe handler panic"),
            Step::Hang => std::future::pending().await,
        }
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        std::future::pending::<()>().await;
    }
}

fn settings() -> ResidentSettings {
    ResidentSettings {
        call_timeout: Duration::from_millis(200),
        deactivate_timeout: Duration::from_millis(100),
        placement_release_timeout: Duration::from_millis(100),
        ..ResidentSettings::default()
    }
}

type Fields = BTreeMap<String, String>;

#[derive(Clone, Default)]
struct Logs(Arc<Mutex<Vec<Fields>>>);

impl Logs {
    fn count(&self, level: &str, message: &str, source: Option<&str>) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|fields| {
                fields["level"] == level
                    && fields["message"] == message
                    && fields.get("source").map(String::as_str) == source
                    && fields["resident"] == Probe::NAME
            })
            .count()
    }

    fn located(&self, message: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .iter()
            .filter(|fields| {
                fields["message"] == message
                    && fields
                        .get("location")
                        .is_some_and(|location| location.contains("owner_outcomes.rs"))
            })
            .count()
    }
}

static HOOK_PAYLOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// 应用自己的 hook 先于框架 hook 安装；被兜住的 handler panic 不应带着 payload 到达它。
fn record_hook_payloads() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let payload = info.payload_as_str().unwrap_or_default().to_owned();
        HOOK_PAYLOADS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(payload);
        previous(info);
    }));
    kxed_core::install_handler_panic_hook();
}

struct Visitor(Fields);

impl Visit for Visitor {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

impl Subscriber for Logs {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("kxed_runtime::resident")
    }

    fn event(&self, event: &Event<'_>) {
        let mut visitor = Visitor(Fields::new());
        let level = event.metadata().level().to_string();
        visitor.0.insert("level".into(), level);
        event.record(&mut visitor);
        self.0.lock().unwrap().push(visitor.0);
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

#[tokio::test]
async fn owner_counts_and_logs_every_handler_outcome() {
    record_hook_payloads();
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());
    let probe = service.resident::<Probe>(ResidentId::new("room").unwrap());

    assert_eq!(probe.call(Step::Succeed).await, Ok(Unit));
    assert_eq!(
        probe.call(Step::Fail).await,
        Err(ResidentCallError::Business(Unit))
    );
    assert_eq!(probe.call(Step::Panic).await, Err(ResidentCallError::Panic));
    wait_until(|| service.active() == 0, "panic 的激活没有结束").await;
    assert_eq!(
        probe.call(Step::Hang).await,
        Err(ResidentCallError::Timeout)
    );
    // panic 与超时都结束本次激活，停用期间与排在它们后面的 notify 会被丢弃，所以等上一次停用结束后再发。
    wait_until(|| service.active() == 0, "超时的激活没有结束").await;
    for step in [Step::Succeed, Step::Fail, Step::Panic] {
        probe
            .notify(step)
            .await
            .expect("the owner accepts the notify");
    }
    wait_until(
        || service.metrics_snapshot().deactivate_interrupted == 3,
        "notify panic 没有结束本次激活",
    )
    .await;
    wait_until(|| service.active() == 0, "panic 的激活没有结束").await;
    probe
        .notify(Step::Hang)
        .await
        .expect("the owner accepts the notify");
    wait_until(
        || service.metrics_snapshot().deactivate_interrupted == 4,
        "notify 超时没有结束本次激活",
    )
    .await;

    let snapshot = service.metrics_snapshot();
    let observed = [
        snapshot.handle_call_ok,
        snapshot.handle_call_business,
        snapshot.handle_call_panic,
        snapshot.handle_call_timeout,
        snapshot.handle_notify_ok,
        snapshot.handle_notify_business,
        snapshot.handle_notify_panic,
        snapshot.handle_notify_timeout,
    ];
    assert_eq!(observed, [1; 8]);
    assert_eq!(snapshot.activate_ok, 4, "每次中断后的下一次调用都重新激活");
    assert_eq!(snapshot.mailbox_drop_total, 0);
    let rendered = service.render_metrics();
    assert!(rendered.contains("kxed_resident_deactivate_total{reason=\"interrupted\"} 4"));
    assert!(
        rendered.contains("kxed_resident_handle_total{source=\"notify\",outcome=\"business\"} 1")
    );
    assert!(rendered.contains("kxed_resident_handle_total{source=\"call\",outcome=\"timeout\"} 1"));

    let panicked = "resident handler panicked";
    let timed_out = "resident handler exceeded call_timeout and was cancelled; the activation ends and the next call reactivates";
    let notify_failed = "resident notify handler returned an error";
    assert_eq!(logs.count("ERROR", panicked, Some("call")), 1);
    assert_eq!(logs.count("ERROR", panicked, Some("notify")), 1);
    assert_eq!(logs.count("WARN", timed_out, Some("call")), 1);
    assert_eq!(logs.count("WARN", timed_out, Some("notify")), 1);
    assert_eq!(logs.count("WARN", notify_failed, Some("notify")), 1);
    assert_eq!(logs.located(panicked), 2);
    let payloads = HOOK_PAYLOADS.lock().unwrap_or_else(PoisonError::into_inner);
    assert!(
        payloads
            .iter()
            .all(|payload| !payload.contains("probe handler panic")),
        "resident handler panic payload reached the process panic hook: {payloads:?}"
    );
}

#[tokio::test]
async fn owner_logs_failed_activation_and_forced_deactivation() {
    let logs = Logs::default();
    let _subscriber = tracing::subscriber::set_default(logs.clone());
    kxed_core::testing::pin_callsite_interest();
    let service = Arc::new(ResidentService::new(settings(), AppState::default()).unwrap());

    let refused = service.resident::<Probe>(ResidentId::new("refuse").unwrap());
    assert_eq!(
        refused.call(Step::Succeed).await,
        Err(ResidentCallError::Activate(Unit))
    );
    let wedged = service.resident::<Probe>(ResidentId::new("wedged").unwrap());
    assert_eq!(wedged.call(Step::Succeed).await, Ok(Unit));
    assert_eq!(wedged.stop().await, Ok(true));
    wait_until(
        || service.metrics_snapshot().deactivate_force_total == 1,
        "deactivate 没有被 deactivate_timeout 取消",
    )
    .await;

    assert_eq!(service.metrics_snapshot().activate_business, 1);
    let refused = "resident activate returned an error";
    let forced = "resident deactivate exceeded deactivate_timeout and was cancelled; entity state may not have been persisted";
    assert_eq!(logs.count("WARN", refused, None), 1);
    assert_eq!(logs.count("WARN", forced, None), 1);
}
