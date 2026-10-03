use super::*;
use crate::session::{SESSION_ASK_CLASS_HANDLERS, SESSION_ASK_HANDLERS};
use crate::types::{KIND_RESIDENT_CALL, KIND_TASK_EXECUTE};
use std::pin::Pin;

const HOLD: &[u8] = b"hold";

/// payload 为 `hold` 的 ask 挂起不返回，其余立即回显。
struct HoldingHandler(AtomicU64);

impl MailboxHandler for HoldingHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        if envelope.payload.as_ref() != HOLD {
            return Box::pin(async move { Ok(envelope.payload) });
        }
        self.0.fetch_add(1, Ordering::AcqRel);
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

async fn settle_at(handler: &HoldingHandler, running: usize) {
    tokio::time::timeout(Duration::from_secs(5), async {
        while handler.0.load(Ordering::Acquire) < running as u64 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("held asks did not start");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(handler.0.load(Ordering::Acquire), running as u64);
}

/// 一类挂起的 handler 只占满本类别额度，别的类别照常执行；多类别合计仍受每 session 总额度约束。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stalled_ask_class_leaves_room_for_other_classes() {
    let handler = Arc::new(HoldingHandler(AtomicU64::new(0)));
    let (caller, callee) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let peer = callee.local_id();

    hold(&caller, peer, 40, SESSION_ASK_HANDLERS);
    settle_at(&handler, SESSION_ASK_CLASS_HANDLERS).await;
    let reply = tokio::time::timeout(
        Duration::from_secs(2),
        caller.ask(
            Dest::Node(peer),
            KIND_RESIDENT_CALL,
            Bytes::from_static(b"go"),
            Duration::from_secs(2),
        ),
    )
    .await
    .expect("another class queued behind the stalled class");
    assert_eq!(reply, Ok(Bytes::from_static(b"go")));

    hold(&caller, peer, KIND_TASK_EXECUTE, SESSION_ASK_CLASS_HANDLERS);
    settle_at(&handler, SESSION_ASK_HANDLERS).await;

    callee
        .shutdown_by(Instant::now() + Duration::from_millis(200))
        .await;
    caller.shutdown().await;
}
