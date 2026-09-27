use kxed_core::plugin::{Plugin, PluginFuture, PluginManager, PluginStart};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::sync::mpsc;

struct Consumer {
    receiver: Option<mpsc::Receiver<()>>,
    completed: Arc<AtomicUsize>,
}

impl Plugin for Consumer {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let mut receiver = self.receiver.take().unwrap();
            let completed = self.completed.clone();
            ctx.spawn("consumer", async move {
                while receiver.recv().await.is_some() {
                    completed.fetch_add(1, Ordering::AcqRel);
                }
                Ok(())
            })
        })
    }
}

#[tokio::test]
async fn a_committed_service_drains_work_even_when_stop_arrives_before_its_next_poll() {
    const ATTEMPTS: usize = 32;
    let completed = Arc::new(AtomicUsize::new(0));
    for _ in 0..ATTEMPTS {
        let (sender, receiver) = mpsc::channel(1);
        let mut manager = PluginManager::new();
        manager
            .register(Consumer {
                receiver: Some(receiver),
                completed: completed.clone(),
            })
            .unwrap();
        manager.build().unwrap();
        manager.start().await.unwrap();
        manager.ready().await.unwrap();
        assert!(manager.readiness().is_ready());
        sender.try_send(()).unwrap();
        drop(sender);
        // 不 yield，让 Active 和 stop 在 consumer 下一次 poll 时同时可见。
        manager.shutdown().await.unwrap();
    }
    assert_eq!(
        completed.load(Ordering::Acquire),
        ATTEMPTS,
        "shutdown silently discarded work accepted after startup committed"
    );
}
