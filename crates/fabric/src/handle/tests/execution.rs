use super::*;

/// 两个 handler 必须同时在途且分属不同 task：同一 task 内轮询的 future 会一起被阻塞。
/// 等待用异步 sleep，阻塞式自旋会占住刚取走 IO driver 的 worker，第二帧因此无人读取。
struct IndependentTasks {
    entered: Arc<AtomicU64>,
    tasks: Arc<Mutex<Vec<tokio::task::Id>>>,
}

impl MailboxHandler for IndependentTasks {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        let entered = self.entered.clone();
        let tasks = self.tasks.clone();
        Box::pin(async move {
            tasks.lock().push(tokio::task::id());
            entered.fetch_or(u64::from(envelope.payload[0]), Ordering::Release);
            let deadline = Instant::now() + Duration::from_secs(2);
            while entered.load(Ordering::Acquire) != 3 && Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            let tasks = tasks.lock();
            let independent = tasks.len() == 2 && tasks[0] != tasks[1];
            Ok(Bytes::from(vec![u8::from(
                entered.load(Ordering::Acquire) == 3 && independent,
            )]))
        })
    }
}

fn independent_tasks() -> Arc<IndependentTasks> {
    Arc::new(IndependentTasks {
        entered: Arc::new(AtomicU64::new(0)),
        tasks: Arc::new(Mutex::new(Vec::new())),
    })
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
            "两个 handler 必须同时在途且运行在独立 task 上"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn local_asks_run_computation_on_independent_runtime_tasks() {
    let fabric = FabricHandle::boot(
        FabricConfig::with_ephemeral_ports().unwrap(),
        independent_tasks(),
    )
    .await
    .unwrap();
    assert_parallel(&fabric, Dest::Local).await;
    fabric.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn asks_from_one_peer_run_computation_on_independent_runtime_tasks() {
    let (sender, receiver) = tcp_pair(CountingHandler::new(), independent_tasks())
        .await
        .unwrap();
    assert_parallel(&sender, Dest::Node(receiver.local_id())).await;
    sender.shutdown().await;
    receiver.shutdown().await;
}
