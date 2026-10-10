use super::*;
use futures_util::future::BoxFuture;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
struct RecordingSink {
    terminated: AtomicBool,
}

impl ConnectionSink for RecordingSink {
    fn request_context(&self) -> Option<&RequestContext> {
        None
    }

    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        Ok(())
    }

    fn send_text(&self, _: Utf8Bytes) -> Result<(), Reject> {
        Ok(())
    }

    fn send_text_wait(&self, _: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        Box::pin(async { Ok(()) })
    }

    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }

    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }

    fn join(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }

    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }

    fn close(&self) -> Result<(), Reject> {
        self.terminate();
        Ok(())
    }

    fn terminate(&self) {
        self.terminated.store(true, Ordering::SeqCst);
    }

    fn is_terminated(&self) -> bool {
        self.terminated.load(Ordering::SeqCst)
    }
}

fn io_failure(kind: std::io::ErrorKind) -> axum::Error {
    axum::Error::new(tungstenite::Error::Io(kind.into()))
}

/// 用给定的 socket 事件序列驱动读泵，返回 handler 依次看到的 `recv` 结果与 sink 是否被终止。
async fn receive_through_pump(
    events: Vec<Result<Message, axum::Error>>,
) -> (Vec<Result<Option<String>, StatusCode>>, bool) {
    let (pump, receiver) = pump::ReadPump::new(futures_util::stream::iter(events), None);
    let sink = Arc::new(RecordingSink::default());
    let (_stop, shutdown) = watch::channel(false);
    let mut ws = Ws {
        inbound: Inbound::Pumped(receiver),
        app: app_of(sink.as_ref()),
        sink: sink.clone(),
        shutdown,
        protocol: None,
    };
    let handler = async {
        let mut seen = Vec::new();
        loop {
            let received = ws.recv().await;
            let done = !matches!(received, Ok(Some(_)));
            seen.push(received.map_err(|error| error.status()).map(|frame| {
                frame.map(|frame| match frame {
                    WsFrame::Text(text) => text.as_str().to_owned(),
                    WsFrame::Binary(_) => "binary".to_owned(),
                })
            }));
            if done {
                return seen;
            }
        }
    };
    let (seen, _) = tokio::join!(handler, pump.run());
    (seen, sink.is_terminated())
}

fn upgraded_with(identities: Option<crate::IdentitySet>) -> Ws {
    let context = RequestContext::new("upgrade", AppState::default());
    if let Some(identities) = identities {
        context.set_identities(identities).unwrap();
    }
    let events = Vec::<Result<Message, axum::Error>>::new();
    let (_, receiver) = pump::ReadPump::new(futures_util::stream::iter(events), None);
    Ws {
        inbound: Inbound::Pumped(receiver),
        app: AppCtx::with_request(context),
        sink: Arc::new(RecordingSink::default()),
        shutdown: watch::channel(false).1,
        protocol: None,
    }
}

#[tokio::test]
async fn require_identity_on_a_socket_answers_like_the_http_context() {
    let guard = crate::GuardName::new("user").unwrap();
    let identity = Identity::new(guard.clone(), "alice", "session").unwrap();
    let signed_in = upgraded_with(Some(crate::IdentitySet::single(Arc::new(identity))));
    assert_eq!(signed_in.require_identity().unwrap().subject(), "alice");
    let anonymous = upgraded_with(None).require_identity().unwrap_err();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    let mut outage = crate::IdentitySet::new(Some(guard.clone()));
    outage.mark_unavailable(guard);
    let unavailable = upgraded_with(Some(outage));
    assert!(unavailable.identity_unavailable());
    let error = unavailable.require_identity().unwrap_err();
    assert_eq!(error.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn a_vanished_peer_ends_recv_as_a_departure_for_every_timeout_and_route_error() {
    use std::io::ErrorKind;
    for kind in [
        ErrorKind::TimedOut,
        ErrorKind::HostUnreachable,
        ErrorKind::NetworkUnreachable,
        ErrorKind::NetworkDown,
        ErrorKind::NotConnected,
        ErrorKind::ConnectionReset,
        ErrorKind::ConnectionAborted,
        ErrorKind::BrokenPipe,
        ErrorKind::UnexpectedEof,
    ] {
        let events = vec![Ok(Message::Text("hello".into())), Err(io_failure(kind))];
        let (seen, terminated) = receive_through_pump(events).await;
        assert_eq!(seen, [Ok(Some("hello".to_owned())), Ok(None)], "{kind:?}");
        assert!(terminated, "{kind:?} terminates the connection");
    }
}

#[tokio::test]
async fn a_local_io_failure_and_a_protocol_violation_keep_their_statuses() {
    let local = io_failure(std::io::ErrorKind::OutOfMemory);
    let (seen, terminated) = receive_through_pump(vec![Err(local)]).await;
    assert_eq!(seen, [Err(StatusCode::INTERNAL_SERVER_ERROR)]);
    assert!(terminated);
    let violation = tungstenite::error::ProtocolError::NonZeroReservedBits;
    let violation = axum::Error::new(tungstenite::Error::Protocol(violation));
    let (seen, _) = receive_through_pump(vec![Err(violation)]).await;
    assert_eq!(seen, [Err(StatusCode::BAD_REQUEST)]);
}

#[tokio::test]
async fn control_frames_are_consumed_by_the_pump_and_close_ends_recv() {
    let events = vec![
        Ok(Message::Ping(Bytes::from_static(b"p"))),
        Ok(Message::Binary(Bytes::from_static(b"b"))),
        Ok(Message::Pong(Bytes::new())),
        Ok(Message::Close(None)),
        Ok(Message::Text("after close".into())),
    ];
    let (seen, terminated) = receive_through_pump(events).await;
    assert_eq!(seen, [Ok(Some("binary".to_owned())), Ok(None)]);
    assert!(terminated);
}

#[tokio::test]
async fn the_pump_keeps_reading_after_a_failure_with_or_without_a_receiver() {
    for keep_receiver in [true, false] {
        let violation = tungstenite::error::ProtocolError::NonZeroReservedBits;
        let events: Vec<Result<Message, axum::Error>> = vec![
            Err(axum::Error::new(tungstenite::Error::Protocol(violation))),
            Ok(Message::Ping(Bytes::new())),
            Ok(Message::Close(None)),
        ];
        let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = read.clone();
        let stream = futures_util::stream::iter(events).inspect(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let (pump, receiver) = pump::ReadPump::new(stream, None);
        let receiver = keep_receiver.then_some(receiver);
        pump.run().await;
        assert_eq!(
            read.load(Ordering::SeqCst),
            3,
            "receiver kept: {keep_receiver}"
        );
        drop(receiver);
    }
}

#[tokio::test]
async fn a_dropped_ws_does_not_stop_the_pump_from_reading() {
    let events: Vec<Result<Message, axum::Error>> = vec![
        Ok(Message::Text("unread".into())),
        Ok(Message::Ping(Bytes::new())),
        Ok(Message::Text("unread".into())),
    ];
    let (pump, receiver) = pump::ReadPump::new(futures_util::stream::iter(events), None);
    drop(receiver);
    tokio::time::timeout(crate::testing::EVENT_LIMIT, pump.run())
        .await
        .expect("the pump reads to the end of the stream without a receiver");
}

const IDLE: std::time::Duration = std::time::Duration::from_secs(10);

/// 每项是「等待多久后到达的消息」，之后流保持 pending，模拟不再发送的对端。
fn delayed(
    events: Vec<(std::time::Duration, Message)>,
) -> impl futures_util::Stream<Item = Result<Message, axum::Error>> + Send + 'static {
    futures_util::stream::iter(events)
        .then(|(delay, message)| async move {
            tokio::time::sleep(delay).await;
            Ok(message)
        })
        .chain(futures_util::stream::pending())
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_ends_the_pump_with_an_idle_timeout() {
    let (pump, mut receiver) = pump::ReadPump::new(delayed(Vec::new()), Some(IDLE));
    let started = tokio::time::Instant::now();
    assert_eq!(pump.run().await, ReadPumpExit::IdleTimeout);
    assert_eq!(started.elapsed(), IDLE);
    assert!(matches!(receiver.recv().await, Some(Ok(None))));
}

#[tokio::test(start_paused = true)]
async fn any_inbound_frame_including_pong_resets_the_idle_clock() {
    let half = IDLE / 2 + std::time::Duration::from_secs(1);
    let events = vec![
        (half, Message::Pong(Bytes::new())),
        (half, Message::Ping(Bytes::new())),
        (half, Message::Pong(Bytes::new())),
    ];
    let (pump, _receiver) = pump::ReadPump::new(delayed(events), Some(IDLE));
    let started = tokio::time::Instant::now();
    assert_eq!(pump.run().await, ReadPumpExit::IdleTimeout);
    assert_eq!(started.elapsed(), half * 3 + IDLE);
}

#[tokio::test(start_paused = true)]
async fn an_unread_buffered_frame_does_not_count_as_idle() {
    let events = vec![
        (std::time::Duration::ZERO, Message::Text("first".into())),
        (std::time::Duration::ZERO, Message::Text("second".into())),
    ];
    let (pump, mut receiver) = pump::ReadPump::new(delayed(events), Some(IDLE));
    let pump = tokio::spawn(pump.run());
    tokio::time::sleep(IDLE * 5).await;
    assert!(!pump.is_finished(), "a pump parked on reserve is not idle");
    assert!(matches!(receiver.recv().await, Some(Ok(Some(_)))));
    assert!(matches!(receiver.recv().await, Some(Ok(Some(_)))));
    let exit = pump.await.expect("pump task");
    assert_eq!(exit, ReadPumpExit::IdleTimeout);
}
