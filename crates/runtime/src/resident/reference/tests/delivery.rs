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

static COUNTED_HANDLES: AtomicUsize = AtomicUsize::new(0);

/// 本地调用计数的最小 Resident，用于核对进入 handler 前后的编解码错误分类与指标。
struct CountedRoom;

impl Resident for CountedRoom {
    type Call = Call;
    type Reply = Reply;
    type Error = kxed_core::AppErr;
    const NAME: &'static str = "kxed.resident.tests.reference-counted-room";
    const KEY: u64 = 40_602;
    const MAX_ENCODED_CALL_BYTES: usize = 256;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, kxed_core::AppErr> {
        Ok(CountedRoom)
    }

    async fn handle(
        &mut self,
        _call: Call,
        _ctx: &ResidentCtx,
    ) -> Result<Reply, kxed_core::AppErr> {
        COUNTED_HANDLES.fetch_add(1, Ordering::SeqCst);
        Ok(Reply::Count(1))
    }
}

/// 模拟 `#[handles]` 应答类型不兼容：`handle` 已执行并编码出合法外层应答，但调用方 `from_reply` 解码失败。
struct MismatchedReplyCall;

impl crate::resident::ResidentMessage<CountedRoom> for MismatchedReplyCall {
    type Reply = u64;

    fn into_call(self) -> Result<Call, ResidentCallError<kxed_core::AppErr>> {
        Ok(Call::Increment)
    }

    fn from_reply(_reply: Reply) -> Option<u64> {
        None
    }
}

/// 模拟进入处理器前的输入编解码失败：消息未发出，处理器未执行。
struct InvalidInputCall;

impl crate::resident::ResidentMessage<CountedRoom> for InvalidInputCall {
    type Reply = u64;

    fn into_call(self) -> Result<Call, ResidentCallError<kxed_core::AppErr>> {
        Err(ResidentCallError::Codec)
    }

    fn from_reply(_reply: Reply) -> Option<u64> {
        Some(1)
    }
}

/// 模拟远端归属节点已执行 `handle` 并返回合法外层 `ResidentCallReply::Ok(Reply)`。
struct RemoteOkReply {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for RemoteOkReply {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let body = wire::encode_bounded(&Reply::Count(1), wire::MAX_PAYLOAD).expect("body fits");
        let reply = ResidentCallReply::Ok(body);
        let encoded = wire::encode_bounded(&reply, wire::MAX_PAYLOAD).expect("reply fits");
        Box::pin(async move { Ok(encoded) })
    }
}

/// 模拟远端在进入处理器前即因输入帧解码失败返回 `ResidentCallReply::Codec`。
struct RemoteCodecReject {
    calls: Arc<AtomicUsize>,
}

impl MailboxHandler for RemoteCodecReject {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> AskFuture {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let encoded = wire::encode_bounded(&ResidentCallReply::Codec, wire::MAX_PAYLOAD)
            .expect("codec reply fits");
        Box::pin(async move { Ok(encoded) })
    }
}

/// 回归 F05：本地与远端路径上 `from_reply` 解码失败均表明处理器已执行，返回 `ReplyUndeliverable`（非 `Settled`、`may_have_executed() == true`）并在解码后计入 `call_reply_undeliverable`；
/// 进入处理器前的输入解码失败保持 `Codec`（`Settled`、`may_have_executed() == false`）且处理器计数不变。
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn local_and_remote_reply_decode_failures_report_undeliverable_after_decode() {
    use kxed_core::{CallFailure, FailureClass};

    // 本地路径：处理器已执行，出站应答解码失败 -> ReplyUndeliverable + 指标在解码后记账。
    let local_service =
        Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap());
    let local_room = local_service.resident::<CountedRoom>(ResidentId::new("f05-local").unwrap());
    let before_calls = COUNTED_HANDLES.load(Ordering::SeqCst);
    let err = local_room
        .call(MismatchedReplyCall)
        .await
        .expect_err("mismatched reply must fail");
    assert_eq!(err, ResidentCallError::ReplyUndeliverable);
    assert_eq!(COUNTED_HANDLES.load(Ordering::SeqCst), before_calls + 1);
    assert_eq!(err.class(), FailureClass::Indeterminate);
    assert!(err.may_have_executed());
    let local_metrics = local_service.metrics_snapshot();
    assert_eq!(local_metrics.call_ok, 0);
    assert_eq!(local_metrics.call_reply_undeliverable, 1);

    // 本地路径：进入处理器前输入编码失败 -> Codec / Settled / may_have_executed() == false。
    let input_err = local_room
        .call(InvalidInputCall)
        .await
        .expect_err("invalid input must fail before handler");
    assert_eq!(input_err, ResidentCallError::Codec);
    assert_eq!(COUNTED_HANDLES.load(Ordering::SeqCst), before_calls + 1);
    assert_eq!(input_err.class(), FailureClass::Settled);
    assert!(!input_err.may_have_executed());
    let local_metrics = local_service.metrics_snapshot();
    assert_eq!(local_metrics.call_ok, 0);
    assert_eq!(local_metrics.call_reply_undeliverable, 1);
    assert!(
        local_service
            .render_metrics()
            .contains("kxed_resident_call_total{outcome=\"codec\"} 1")
    );

    // 远端路径：对端已执行并回传合法外层 Ok，但调用方 `from_reply` 解码失败 -> 与本地等价。
    let remote_calls = Arc::new(AtomicUsize::new(0));
    let (sender, receiver) = tcp_pair(
        Arc::new(Silent),
        Arc::new(RemoteOkReply {
            calls: remote_calls.clone(),
        }),
    )
    .await
    .unwrap();
    let remote_service = Arc::new(ResidentService::with_fixed_foreign(
        ResidentSettings::default(),
        AppState::default(),
        sender.clone(),
        receiver.local_id(),
    ));
    let remote_room =
        remote_service.resident::<CountedRoom>(ResidentId::new("f05-remote").unwrap());
    let remote_err = remote_room
        .call(MismatchedReplyCall)
        .await
        .expect_err("remote mismatched reply must fail");
    assert_eq!(remote_err, ResidentCallError::ReplyUndeliverable);
    assert_eq!(remote_calls.load(Ordering::SeqCst), 1);
    assert_eq!(remote_err.class(), FailureClass::Indeterminate);
    assert!(remote_err.may_have_executed());
    let remote_metrics = remote_service.metrics_snapshot();
    assert_eq!(remote_metrics.call_ok, 0);
    assert_eq!(remote_metrics.call_reply_undeliverable, 1);
    assert_eq!(remote_metrics.call_retry_total, 0);
    sender.shutdown().await;
    receiver.shutdown().await;

    // 远端路径：入站输入解码失败返回 Codec -> Settled / may_have_executed() == false。
    let reject_calls = Arc::new(AtomicUsize::new(0));
    let (sender2, receiver2) = tcp_pair(
        Arc::new(Silent),
        Arc::new(RemoteCodecReject {
            calls: reject_calls.clone(),
        }),
    )
    .await
    .unwrap();
    let reject_service = Arc::new(ResidentService::with_fixed_foreign(
        ResidentSettings::default(),
        AppState::default(),
        sender2.clone(),
        receiver2.local_id(),
    ));
    let reject_room =
        reject_service.resident::<CountedRoom>(ResidentId::new("f05-remote-codec").unwrap());
    let reject_err = reject_room
        .call(MismatchedReplyCall)
        .await
        .expect_err("remote input decode rejection must fail with Codec");
    assert_eq!(reject_err, ResidentCallError::Codec);
    assert_eq!(reject_calls.load(Ordering::SeqCst), 1);
    assert_eq!(reject_err.class(), FailureClass::Settled);
    assert!(!reject_err.may_have_executed());
    let reject_metrics = reject_service.metrics_snapshot();
    assert_eq!(reject_metrics.call_ok, 0);
    assert_eq!(reject_metrics.call_reply_undeliverable, 0);
    assert!(
        reject_service
            .render_metrics()
            .contains("kxed_resident_call_total{outcome=\"codec\"} 1")
    );
    sender2.shutdown().await;
    receiver2.shutdown().await;
}
