use super::*;

struct ConcurrentCompute {
    entered: Arc<AtomicU64>,
}

impl MailboxHandler for ConcurrentCompute {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        let entered = self.entered.clone();
        Box::pin(async move {
            entered.fetch_or(u64::from(envelope.payload[0]), Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(2);
            while entered.load(Ordering::Acquire) != 3 && Instant::now() < deadline {
                std::hint::spin_loop();
            }
            Ok(Bytes::from(vec![u8::from(
                entered.load(Ordering::Acquire) == 3,
            )]))
        })
    }
}

async fn assert_parallel(sender: &FabricHandle, destination: Dest) {
    let calls = [1u8, 2]
        .into_iter()
        .map(|id| {
            let sender = sender.clone();
            let destination = destination.clone();
            tokio::spawn(async move {
                sender
                    .ask(
                        destination,
                        40,
                        Bytes::from(vec![id]),
                        Duration::from_secs(5),
                    )
                    .await
            })
        })
        .collect::<Vec<_>>();
    for call in calls {
        assert_eq!(
            call.await.unwrap().unwrap().as_ref(),
            &[1],
            "两个计算 future 必须同时执行"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_asks_run_computation_on_independent_runtime_tasks() {
    let handler = Arc::new(ConcurrentCompute {
        entered: Arc::new(AtomicU64::new(0)),
    });
    let fabric = FabricHandle::boot(FabricConfig::with_ephemeral_ports().unwrap(), handler)
        .await
        .unwrap();
    assert_parallel(&fabric, Dest::Local).await;
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn asks_from_one_peer_run_computation_on_independent_runtime_tasks() {
    let handler = Arc::new(ConcurrentCompute {
        entered: Arc::new(AtomicU64::new(0)),
    });
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler).await.unwrap();
    assert_parallel(&sender, Dest::Node(receiver.local_id())).await;
    sender.shutdown().await;
    receiver.shutdown().await;
}
