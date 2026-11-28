use super::*;
use crate::resident::actor::{CallReply, Envelope, PendingCall};
use crate::resident::error::ResidentCallError;
use crate::resident::DeactivateReason;
use kxed_core::AppCtxAccess as _;
use tokio::sync::oneshot;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
enum Step {
    Hang,
    Panic,
    Answer,
}

#[derive(Default)]
struct Observed {
    fences: Mutex<Vec<u64>>,
    reasons: Mutex<Vec<DeactivateReason>>,
}

struct Interrupted(Arc<Observed>);

impl Resident for Interrupted {
    type Call = Step;
    type Reply = u64;
    type Error = Unit;
    const NAME: &'static str = "kxed.resident.tests.handle-interrupted";
    const KEY: u64 = 40_830;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(ctx: &ResidentCtx) -> Result<Self, Unit> {
        let observed = ctx.state::<Observed>().unwrap();
        observed.fences.lock().unwrap().push(ctx.fence());
        Ok(Self(observed))
    }

    async fn handle(&mut self, step: Step, ctx: &ResidentCtx) -> Result<u64, Unit> {
        match step {
            Step::Hang => std::future::pending().await,
            Step::Panic => panic!("interrupted handler panic"),
            Step::Answer => Ok(ctx.fence()),
        }
    }

    async fn deactivate(&mut self, reason: DeactivateReason, _ctx: &ResidentCtx) {
        self.0.reasons.lock().unwrap().push(reason);
    }
}

/// 超时与 panic 都结束本次激活：排在后面的调用从未进过 handler，交回 `Unavailable`；`deactivate` 收到 `Interrupted`，下一次调用以更大的 fence 重新 `activate`。
#[tokio::test(start_paused = true)]
async fn an_interrupted_handler_ends_the_activation_and_the_next_call_gets_a_larger_fence() {
    let state = AppState::with_framework_state(Observed::default()).unwrap();
    let observed = state.get::<Observed>().unwrap();
    let service = Arc::new(ResidentService::new(settings(), state).unwrap());
    let id = ResidentId::new("interrupted").unwrap();
    let resident = service.resident::<Interrupted>(id.clone());
    let first = resident.call(Step::Answer).await.unwrap();

    for step in [Step::Hang, Step::Panic] {
        let Ok(RouteTarget::Local(handle, _budget)) = service.route::<Interrupted>(&id, 0) else {
            panic!("单进程总是 owner");
        };
        let mut replies = Vec::new();
        for call in [step, Step::Answer] {
            let (reply, answered) = oneshot::channel();
            let envelope = Envelope::<Interrupted>::Call(PendingCall::new(call, reply));
            handle.inbox.send(Box::new(envelope)).await.unwrap();
            replies.push(answered);
        }
        let interrupted = replies.remove(0).await.unwrap();
        let expected = match step {
            Step::Hang => ResidentCallError::Timeout,
            _ => ResidentCallError::Panic,
        };
        assert!(matches!(interrupted, CallReply::Done(Err(error)) if error == expected));
        assert!(matches!(
            replies.remove(0).await.unwrap(),
            CallReply::Returned(ResidentCallError::Unavailable, Step::Answer)
        ));
        wait_until(|| service.active() == 0, "中断的激活没有移除 slot").await;
    }

    let next = resident.call(Step::Answer).await.unwrap();
    assert!(next > first, "fence {next} is not above {first}");
    assert_eq!(observed.fences.lock().unwrap().len(), 3);
    assert_eq!(
        *observed.reasons.lock().unwrap(),
        [DeactivateReason::Interrupted; 2]
    );
    let snapshot = service.metrics_snapshot();
    assert_eq!(snapshot.deactivate_interrupted, 2);
    assert_eq!(snapshot.mailbox_drop_total, 0);
}
