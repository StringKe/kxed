use super::*;
use crate::fabric::session::{SESSION_ASK_CLASS_HANDLERS, SESSION_ASK_HANDLERS};
use crate::fabric::types::{KIND_RESIDENT_CALL, KIND_TASK_EXECUTE};
use std::pin::Pin;

const HOLD: &[u8] = b"hold";

/// payload 为 `hold` 的 ask 挂起不返回，其余立即回显；tell 只计数，用作同序标记。
#[derive(Default)]
struct HoldingHandler {
    held: AtomicU64,
    tells: AtomicU64,
}

impl MailboxHandler for HoldingHandler {
    fn on_tell(&self, _envelope: Envelope) {
        self.tells.fetch_add(1, Ordering::AcqRel);
    }

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        if envelope.payload.as_ref() != HOLD {
            return Box::pin(async move { Ok(envelope.payload) });
        }
        self.held.fetch_add(1, Ordering::AcqRel);
        Box::pin(std::future::pending())
    }
}

fn hold(caller: &FabricHandle, peer: NodeId, kind: u16, count: usize) {
    for _ in 0..count {
        let caller = caller.clone();
        tokio::spawn(async move {
            let _ = caller
                .ask(
                    Dest::Node(peer),
                    kind,
                    Bytes::from_static(HOLD),
                    Duration::from_secs(30),
                )
                .await;
        });
    }
}

/// 已发出 `sent` 个 hold，断言恰好 `running` 个开始执行，其余停在额度上。
async fn settle_at(
    caller: &FabricHandle,
    callee: &FabricHandle,
    handler: &HoldingHandler,
    sent: usize,
    running: usize,
) {
    let in_flight = &callee.inner.metrics.remote_ask_in_flight;
    let marks = handler.tells.load(Ordering::Acquire) + 1;
    tokio::time::timeout(EVENT_LIMIT, async {
        while in_flight.load(Ordering::Acquire) != sent as u64 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // 全部 hold 已到达后再发标记：它排在队列末尾，执行到它时之前的 ask 都已取过额度。
        let peer = callee.local_id();
        assert_eq!(caller.tell(Dest::Node(peer), 40, Bytes::new()), Ok(()));
        while handler.tells.load(Ordering::Acquire) < marks
            || handler.held.load(Ordering::Acquire) < running as u64
        {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("held asks did not arrive and start");
    let session = current_session(callee, caller.local_id()).expect("caller session");
    assert_eq!(
        session.idle_ask_handlers(),
        SESSION_ASK_HANDLERS - running,
        "an ask beyond its class share was admitted"
    );
    assert_eq!(handler.held.load(Ordering::Acquire), running as u64);
}

/// 一类挂起的 handler 只占满本类别额度，别的类别照常执行；多类别合计仍受每 session 总额度约束。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_ask_class_leaves_room_for_other_classes() {
    let handler = Arc::new(HoldingHandler::default());
    let (caller, callee) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let peer = callee.local_id();

    hold(&caller, peer, 40, SESSION_ASK_HANDLERS);
    settle_at(
        &caller,
        &callee,
        &handler,
        SESSION_ASK_HANDLERS,
        SESSION_ASK_CLASS_HANDLERS,
    )
    .await;
    let reply = tokio::time::timeout(
        EVENT_LIMIT,
        caller.ask(
            Dest::Node(peer),
            KIND_RESIDENT_CALL,
            Bytes::from_static(b"go"),
            kxed_core::testing::UNTESTED_DEADLINE,
        ),
    )
    .await
    .expect("another class queued behind the stalled class");
    assert_eq!(reply, Ok(Bytes::from_static(b"go")));

    hold(&caller, peer, KIND_TASK_EXECUTE, SESSION_ASK_CLASS_HANDLERS);
    settle_at(
        &caller,
        &callee,
        &handler,
        SESSION_ASK_HANDLERS + SESSION_ASK_CLASS_HANDLERS,
        SESSION_ASK_HANDLERS,
    )
    .await;

    callee
        .shutdown_by(Instant::now() + Duration::from_millis(200))
        .await;
    caller.shutdown().await;
}
