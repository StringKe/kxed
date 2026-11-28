use super::*;

pub(super) fn small() -> Bytes {
    Bytes::from_static(&[0u8; 64])
}

struct DropFlag(Arc<std::sync::atomic::AtomicBool>);

impl Drop for DropFlag {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

pub(super) struct PendingHandler {
    started: Arc<tokio::sync::Notify>,
    dropped: Arc<std::sync::atomic::AtomicBool>,
}

impl PendingHandler {
    pub(super) fn new() -> (
        Arc<Self>,
        Arc<tokio::sync::Notify>,
        Arc<std::sync::atomic::AtomicBool>,
    ) {
        let started = Arc::new(tokio::sync::Notify::new());
        let dropped = Arc::new(std::sync::atomic::AtomicBool::new(false));
        (
            Arc::new(Self {
                started: started.clone(),
                dropped: dropped.clone(),
            }),
            started,
            dropped,
        )
    }
}

impl MailboxHandler for PendingHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        let started = self.started.clone();
        let dropped = self.dropped.clone();
        Box::pin(async move {
            let _drop = DropFlag(dropped);
            started.notify_one();
            std::future::pending::<Result<Bytes, AskHandlerError>>().await
        })
    }
}
