use crate::run::{long_cycle, saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use bytes::Bytes;
use kxed_fabric::{
    tcp_pair, AskErr, AskHandlerError, CountingHandler, Dest, EchoHandler, Envelope, FabricHandle,
    MailboxHandler, Reject, MAX_PAYLOAD,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const KIND: u16 = 40;

fn tell_outcome(result: Result<(), Reject>) -> Result<Outcome, String> {
    match result {
        Ok(()) => Ok(Outcome::Accepted),
        Err(Reject::Busy | Reject::TooLarge) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("tell: {other:?}")),
    }
}

fn ask_outcome(result: Result<Bytes, AskErr>) -> Result<Outcome, String> {
    match result {
        Ok(_) => Ok(Outcome::Accepted),
        Err(AskErr::Busy | AskErr::Overloaded | AskErr::TooLarge) => Ok(Outcome::Rejected),
        Err(other) => Err(format!("ask: {other:?}")),
    }
}

/// 拒绝后让出执行权，否则同步 tell 在 Busy 上自旋，消费者得不到时间片。
async fn yielded(outcome: Result<Outcome, String>) -> Result<Outcome, String> {
    if matches!(outcome, Ok(Outcome::Rejected)) {
        tokio::task::yield_now().await;
    }
    outcome
}

/// 恰好 64KiB 的 ask 与多一字节的 tell 交替：超限一律 `TooLarge`，上限内照常往返。
pub(super) async fn payload(window: Duration) -> Result<Report, String> {
    let handle = FabricHandle::local_only(Arc::new(EchoHandler)).await;
    let exact = Bytes::from(vec![7u8; MAX_PAYLOAD]);
    let oversized = Bytes::from(vec![7u8; MAX_PAYLOAD + 1]);
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let handle = handle.clone();
        move || -> LoadFuture {
            let (handle, exact, oversized) = (handle.clone(), exact.clone(), oversized.clone());
            let even = turn.fetch_add(1, Ordering::Relaxed).is_multiple_of(2);
            Box::pin(async move {
                if even {
                    ask_outcome(
                        handle
                            .ask(Dest::Local, KIND, exact, Duration::from_secs(5))
                            .await,
                    )
                } else {
                    yielded(tell_outcome(handle.tell(Dest::Local, KIND, oversized))).await
                }
            })
        }
    };
    let probe = {
        let handle = handle.clone();
        async move {
            let reply = handle
                .ask(
                    Dest::Local,
                    KIND,
                    Bytes::from(vec![1u8; MAX_PAYLOAD]),
                    Duration::from_secs(5),
                )
                .await;
            reply.map(drop).map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 64,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    handle.shutdown().await;
    report
}

/// 每条 tell 占用消费者约 20us，生产者远快于消费者，本机 mailbox 持续处于 4096 条满载。
struct SlowConsumer {
    consumed: AtomicU64,
}

impl MailboxHandler for SlowConsumer {
    fn on_tell(&self, _env: Envelope) {
        let started = Instant::now();
        while started.elapsed() < Duration::from_micros(20) {
            std::hint::spin_loop();
        }
        self.consumed.fetch_add(1, Ordering::Relaxed);
    }

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move { Ok(env.payload) })
    }
}

pub(super) async fn local_mailbox(window: Duration) -> Result<Report, String> {
    let consumer = Arc::new(SlowConsumer {
        consumed: AtomicU64::new(0),
    });
    let handle = FabricHandle::local_only(consumer.clone()).await;
    let payload = kxed_bench::small();
    let load = {
        let handle = handle.clone();
        move || -> LoadFuture {
            let result = tell_outcome(handle.tell(Dest::Local, KIND, payload.clone()));
            Box::pin(yielded(result))
        }
    };
    let probe = consumed_after_tell(handle.clone(), consumer.clone());
    let plan = Plan {
        concurrency: 16,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    let report = saturate(window, plan, load, probe).await;
    handle.shutdown().await;
    report
}

async fn consumed_after_tell(
    handle: FabricHandle,
    consumer: Arc<SlowConsumer>,
) -> Result<(), String> {
    let before = consumer.consumed.load(Ordering::Relaxed);
    handle
        .tell(Dest::Local, KIND, kxed_bench::small())
        .map_err(|error| format!("{error:?}"))?;
    while consumer.consumed.load(Ordering::Relaxed) <= before {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    Ok(())
}

/// 对端暂停读取后发送方只能用掉初始 credit，其余 tell 立即 `Busy`；恢复读取后 credit 归还、tell 重新被接纳。
pub(super) async fn peer_credit(window: Duration) -> Result<Report, String> {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), CountingHandler::new())
        .await
        .map_err(|error| error.to_string())?;
    let peer = receiver.local_id();
    receiver.pause_all_peers(true);
    let payload = kxed_bench::small();
    let load = {
        let sender = sender.clone();
        move || -> LoadFuture {
            Box::pin(yielded(tell_outcome(sender.tell(
                Dest::Node(peer),
                KIND,
                payload.clone(),
            ))))
        }
    };
    let probe = {
        let (sender, receiver) = (sender.clone(), receiver.clone());
        async move {
            receiver.pause_all_peers(false);
            loop {
                match sender.tell(Dest::Node(peer), KIND, kxed_bench::small()) {
                    Ok(()) => return Ok(()),
                    Err(Reject::Busy) => tokio::time::sleep(Duration::from_millis(5)).await,
                    Err(other) => return Err(format!("{other:?}")),
                }
            }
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

/// 对端每个 ask 延迟 50ms 应答，2048 个并发调用方让在途 ask 持续顶住 1024 个等待槽与对端 handler 并发上限。
struct DelayedEcho;

impl MailboxHandler for DelayedEcho {
    fn on_tell(&self, _env: Envelope) {}

    fn on_ask(
        &self,
        env: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            Ok(env.payload)
        })
    }
}

/// 远端 ask 先被 peer credit 256 挡住（L4），到不了 1024 槽的 ask table；本机 ask 同样占表项，
/// 2048 个并发在 50ms handler 上把表打满，拒绝必须是 `Overloaded`。
pub(super) async fn ask_slots(window: Duration) -> Result<Report, String> {
    let handle = FabricHandle::local_only(Arc::new(DelayedEcho)).await;
    let overloaded = Arc::new(AtomicU64::new(0));
    let load = {
        let (handle, overloaded) = (handle.clone(), overloaded.clone());
        move || -> LoadFuture {
            let (handle, overloaded) = (handle.clone(), overloaded.clone());
            Box::pin(async move {
                let result = handle
                    .ask(
                        Dest::Local,
                        KIND,
                        kxed_bench::small(),
                        Duration::from_secs(5),
                    )
                    .await;
                if matches!(result, Err(AskErr::Overloaded)) {
                    overloaded.fetch_add(1, Ordering::Relaxed);
                }
                yielded(ask_outcome(result)).await
            })
        }
    };
    let probe = {
        let handle = handle.clone();
        async move {
            if overloaded.load(Ordering::Relaxed) == 0 {
                return Err("no ask was rejected by the full ask table".into());
            }
            handle
                .ask(
                    Dest::Local,
                    KIND,
                    kxed_bench::small(),
                    Duration::from_secs(5),
                )
                .await
                .map(drop)
                .map_err(|error| format!("{error:?}"))
        }
    };
    let plan = Plan {
        concurrency: 2_048,
        p99_limit: Duration::from_secs(1),
        overflow: Overflow::Rejects,
    };
    let report = saturate(long_cycle(window), plan, load, probe).await;
    handle.shutdown().await;
    report
}
