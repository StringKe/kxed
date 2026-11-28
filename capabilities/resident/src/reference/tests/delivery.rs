use super::*;

struct OversizedReply {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for OversizedReply {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        let calls = self.calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            Err(AskHandlerError::TooLarge)
        })
    }
}

/// `Duration::MAX` 是业务表达「不设截止」的自然写法，不能在调用方 task 里 panic。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn call_until_accepts_an_unbounded_deadline() {
    let service =
        Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap());
    let counter = service.resident::<Counter>(ResidentId::new("room-unbounded").unwrap());
    assert_eq!(
        counter.call_until(Call::Increment, Duration::MAX).await,
        Ok(Reply::Count(1))
    );
    assert_eq!(
        counter
            .call_until(Call::Increment, Duration::from_secs(u64::MAX))
            .await,
        Ok(Reply::Count(1))
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_executed_call_with_an_oversized_reply_is_never_retried() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(OversizedReply {
        calls: calls.clone(),
    });
    let (sender, receiver) = tcp_pair(Arc::new(Silent), handler).await.unwrap();
    let settings = ResidentSettings {
        placement_max_redirects: 5,
        ..ResidentSettings::default()
    };
    let service = Arc::new(ResidentService::with_fixed_foreign(
        settings,
        AppState::default(),
        sender.clone(),
        receiver.local_id(),
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::ReplyUndeliverable)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.redirect_total, 0);
    assert_eq!(metrics.call_retry_total, 0);
    assert_eq!(metrics.call_too_large, 0);
    sender.shutdown().await;
    receiver.shutdown().await;
}

/// owner 已执行并回了 `Ok`，但调用方的 `Reply` 形状解不开（滚动升级两端类型不一致）。
struct UndecodableReply {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for UndecodableReply {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let reply = ResidentCallReply::Ok(Bytes::from_static(&[9]));
        let encoded = wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits");
        Box::pin(async move { Ok(encoded) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_executed_call_whose_reply_cannot_be_decoded_is_undeliverable_not_codec() {
    let calls = Arc::new(AtomicUsize::new(0));
    let handler = Arc::new(UndecodableReply {
        calls: calls.clone(),
    });
    let (sender, receiver) = tcp_pair(Arc::new(Silent), handler).await.unwrap();
    let service = Arc::new(ResidentService::with_fixed_foreign(
        ResidentSettings::default(),
        AppState::default(),
        sender.clone(),
        receiver.local_id(),
    ));
    let counter = service.resident::<Counter>(ResidentId::new("room-1").unwrap());

    assert_eq!(
        counter.call(Call::Increment).await,
        Err(ResidentCallError::ReplyUndeliverable)
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    let metrics = service.metrics_snapshot();
    assert_eq!(metrics.call_retry_total, 0);
    assert_eq!(metrics.call_reply_undeliverable, 1);
    sender.shutdown().await;
    receiver.shutdown().await;
}
