use crate::run::{LoadFuture, Outcome, Overflow, Plan, Report, saturate};
use bytes::Bytes;
use kxed_runtime::fabric::{
    AckError, AskHandlerError, CountingHandler, Dest, Envelope, FabricHandle, INITIAL_CREDIT,
    MAX_PAYLOAD, MailboxHandler, NodeId, PROBE_CREDIT_RESERVE, Reject, tcp_pair,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

pub(super) const KIND: u16 = 40;

fn ack_outcome(result: Result<(), AckError>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(AckError::Busy | AckError::PeerBusy | AckError::Overloaded) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("tell_acked: {other:?}")),
    }
}

async fn settle_credit(sender: &FabricHandle, peer: NodeId) {
    while sender.outbound_credit(peer) != INITIAL_CREDIT {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

fn full_payload() -> Bytes {
    Bytes::from(vec![7u8; MAX_PAYLOAD])
}

/// 每 50ms 暂停接收端 consumer 40ms：暂停期间 64KiB 帧排到约 127 条就撞上 8MiB 入站字节预算，其余 `Busy`；
/// 恢复的 10ms 内积压排空。任务总以恢复收尾，probe 等它结束后才判定。
async fn stall_consumer(receiver: FabricHandle, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        receiver.pause_all_peers(true);
        tokio::time::sleep(Duration::from_millis(40)).await;
        receiver.pause_all_peers(false);
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// 发送端在途不超过 32 条满载帧：信用（255）与出站字节预算（8MiB）都到不了，`Busy` 只能来自接收端入站预算。
pub(super) async fn session_inbound(window: Duration) -> Result<Report, String> {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .map_err(|error| error.to_string())?;
    let peer = receiver.local_id();
    let stop = Arc::new(AtomicBool::new(false));
    let stall = tokio::spawn(stall_consumer(receiver.clone(), stop.clone()));
    let stall_abort = stall.abort_handle();
    let payload = full_payload();
    let load = {
        let sender = sender.clone();
        move || -> LoadFuture {
            let (sender, payload) = (sender.clone(), payload.clone());
            Box::pin(async move {
                ack_outcome(
                    sender
                        .tell_acked(Dest::Node(peer), KIND, payload, Duration::from_secs(5))
                        .await,
                )
            })
        }
    };
    let probe = {
        let (sender, receiver) = (sender.clone(), receiver.clone());
        async move {
            stop.store(true, Ordering::Relaxed);
            stall.await.map_err(|error| error.to_string())?;
            receiver.pause_all_peers(false);
            settle_credit(&sender, peer).await;
            sender
                .tell_acked(
                    Dest::Node(peer),
                    KIND,
                    full_payload(),
                    Duration::from_secs(5),
                )
                .await
                .map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 32,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    stall_abort.abort();
    sender.shutdown().await;
    receiver.shutdown().await;
    report
}

/// reader 直接执行 tell，每条自旋 1ms 后才读下一帧：TCP 窗口很快塞满、发送端 writer 停住，满载帧在出站队列约 128 条时撞上 8MiB 字节预算，这时 255 条信用还没用完。
struct SlowReader;

impl MailboxHandler for SlowReader {
    fn on_tell(&self, _env: Envelope) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(1) {
            std::hint::spin_loop();
        }
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(env.payload) })
    }
}

/// 出站字节预算与信用耗尽都返回 `Busy`；拒绝时信用仍高于探针预留就只能是字节预算，probe 要求至少见过一次。
pub(super) async fn session_outbound(window: Duration) -> Result<Report, String> {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), Arc::new(SlowReader))
        .await
        .map_err(|error| error.to_string())?;
    let peer = receiver.local_id();
    let budget_rejects = Arc::new(AtomicU64::new(0));
    let payload = full_payload();
    let load = {
        let (sender, budget_rejects) = (sender.clone(), budget_rejects.clone());
        move || -> LoadFuture {
            let outcome = match sender.tell(Dest::Node(peer), KIND, payload.clone()) {
                Ok(()) => Ok(Outcome::Accepted),
                Err(Reject::Busy) => {
                    if sender.outbound_credit(peer) > PROBE_CREDIT_RESERVE {
                        budget_rejects.fetch_add(1, Ordering::Relaxed);
                    }
                    Ok(Outcome::Rejected)
                }
                Err(other) => Err(format!("tell: {other:?}")),
            };
            Box::pin(async move {
                if matches!(outcome, Ok(Outcome::Rejected)) {
                    tokio::task::yield_now().await;
                }
                outcome
            })
        }
    };
    let probe = {
        let sender = sender.clone();
        async move {
            if budget_rejects.load(Ordering::Relaxed) == 0 {
                return Err(String::from(
                    "every Busy came from exhausted credit; the 8MiB outbound byte budget never bound",
                ));
            }
            settle_credit(&sender, peer).await;
            sender
                .tell(Dest::Node(peer), KIND, full_payload())
                .map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    sender.shutdown().await;
    receiver.shutdown().await;
    report
}
