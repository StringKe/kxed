use super::*;
use parking_lot::Mutex;
use std::sync::atomic::Ordering;

/// 远超单批上限的消息数，确保 worker 需要多轮唤醒才能排空。
const TELLS: u32 = 600;

#[derive(Default)]
struct Recording(Mutex<Vec<u32>>);

impl MailboxHandler for Recording {
    fn on_tell(&self, env: Envelope) {
        let seq = u32::from_le_bytes(env.payload[..4].try_into().expect("sequence payload"));
        self.0.lock().push(seq);
    }

    fn on_ask(
        &self,
        _env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        let seen = self.0.lock().len() as u32;
        Box::pin(async move { Ok(Bytes::copy_from_slice(&seen.to_le_bytes())) })
    }
}

fn sequence(seq: u32) -> Bytes {
    Bytes::copy_from_slice(&seq.to_le_bytes())
}

#[tokio::test]
async fn local_tells_keep_fifo_across_drain_batches_and_precede_a_later_ask() {
    let handler = Arc::new(Recording::default());
    let handle = FabricHandle::local_only(handler.clone()).await;
    for seq in 0..TELLS {
        assert_eq!(handle.tell(Dest::Local, 40, sequence(seq)), Ok(()));
    }
    let seen = handle
        .ask(Dest::Local, 40, Bytes::new(), Duration::from_secs(5))
        .await
        .expect("local ask queued behind Tells must be served");
    assert_eq!(u32::from_le_bytes(seen[..4].try_into().unwrap()), TELLS);
    assert_eq!(*handler.0.lock(), (0..TELLS).collect::<Vec<_>>());
    handle.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_worker_keeps_fifo_while_the_producer_races_the_drain() {
    let handler = Arc::new(Recording::default());
    let handle = FabricHandle::local_only(handler.clone()).await;
    let mut seq = 0u32;
    while seq < 20 * TELLS {
        match handle.tell(Dest::Local, 40, sequence(seq)) {
            Ok(()) => seq += 1,
            Err(Reject::Busy) => tokio::task::yield_now().await,
            Err(other) => panic!("unexpected local Tell reject: {other:?}"),
        }
    }
    tokio::time::timeout(Duration::from_secs(5), async {
        while handler.0.lock().len() < seq as usize {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("local worker did not drain every accepted Tell");
    assert_eq!(*handler.0.lock(), (0..seq).collect::<Vec<_>>());
    assert_eq!(handle.metrics().inbound_drop.load(Ordering::Acquire), 0);
    handle.shutdown().await;
}
