use super::*;
use crate::transport::ws::pump::ReadPump;

fn io_failure(kind: std::io::ErrorKind) -> WsError {
    WsError::Io(kind.into())
}

async fn receive_through_pump(
    events: Vec<Result<WsMessage, WsError>>,
) -> (Vec<Result<Option<String>, StatusCode>>, bool) {
    let (pump, receiver) = ReadPump::new(futures_util::stream::iter(events), None);
    let sink = Arc::new(RecordingSink::default());
    let (_stop, shutdown) = watch::channel(false);
    let mut ws = Ws {
        inbound: Inbound::Pumped(receiver),
        app: app_of(sink.as_ref()),
        sink: sink.clone(),
        shutdown,
        protocol: None,
        handshake_protocols: Arc::from(Vec::<Arc<str>>::new()),
        connection_id: None,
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
        let events = vec![Ok(WsMessage::Text("hello".into())), Err(io_failure(kind))];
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
    let violation = WsError::Protocol("non-zero reserved bits".to_owned());
    let (seen, _) = receive_through_pump(vec![Err(violation)]).await;
    assert_eq!(seen, [Err(StatusCode::BAD_REQUEST)]);
}

#[tokio::test]
async fn control_frames_are_consumed_by_the_pump_and_close_ends_recv() {
    let events = vec![
        Ok(WsMessage::Ping(Bytes::from_static(b"p"))),
        Ok(WsMessage::Binary(Bytes::from_static(b"b"))),
        Ok(WsMessage::Pong(Bytes::new())),
        Ok(WsMessage::Close(None)),
        Ok(WsMessage::Text("after close".into())),
    ];
    let (seen, terminated) = receive_through_pump(events).await;
    assert_eq!(seen, [Ok(Some("binary".to_owned())), Ok(None)]);
    assert!(terminated);
}

#[tokio::test]
async fn the_pump_keeps_reading_after_a_failure_with_or_without_a_receiver() {
    for keep_receiver in [true, false] {
        let events: Vec<Result<WsMessage, WsError>> = vec![
            Err(WsError::Protocol("non-zero reserved bits".to_owned())),
            Ok(WsMessage::Ping(Bytes::new())),
            Ok(WsMessage::Close(None)),
        ];
        let read = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = read.clone();
        let stream = futures_util::stream::iter(events).inspect(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let (pump, receiver) = ReadPump::new(stream, None);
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
    let events: Vec<Result<WsMessage, WsError>> = vec![
        Ok(WsMessage::Text("unread".into())),
        Ok(WsMessage::Ping(Bytes::new())),
        Ok(WsMessage::Text("unread".into())),
    ];
    let (pump, receiver) = ReadPump::new(futures_util::stream::iter(events), None);
    drop(receiver);
    tokio::time::timeout(crate::testing::EVENT_LIMIT, pump.run())
        .await
        .expect("the pump reads to the end of the stream without a receiver");
}

const IDLE: std::time::Duration = std::time::Duration::from_secs(10);

/// 依次按给定延迟产出消息，随后流保持 pending 以模拟静默对端。
fn delayed(
    events: Vec<(std::time::Duration, WsMessage)>,
) -> impl futures_util::Stream<Item = Result<WsMessage, WsError>> + Send + 'static {
    futures_util::stream::iter(events)
        .then(|(delay, message)| async move {
            tokio::time::sleep(delay).await;
            Ok(message)
        })
        .chain(futures_util::stream::pending())
}

#[tokio::test(start_paused = true)]
async fn a_silent_peer_ends_the_pump_with_an_idle_timeout() {
    let (pump, mut receiver) = ReadPump::new(delayed(Vec::new()), Some(IDLE));
    let started = tokio::time::Instant::now();
    assert_eq!(pump.run().await, ReadPumpExit::IdleTimeout);
    assert_eq!(started.elapsed(), IDLE + crate::READ_DEADLINE_RECHECK);
    assert!(matches!(receiver.recv().await, Some(Ok(None))));
}

#[tokio::test(start_paused = true)]
async fn any_inbound_frame_including_pong_resets_the_idle_clock() {
    let half = IDLE / 2 + std::time::Duration::from_secs(1);
    let events = vec![
        (half, WsMessage::Pong(Bytes::new())),
        (half, WsMessage::Ping(Bytes::new())),
        (half, WsMessage::Pong(Bytes::new())),
    ];
    let (pump, _receiver) = ReadPump::new(delayed(events), Some(IDLE));
    let started = tokio::time::Instant::now();
    assert_eq!(pump.run().await, ReadPumpExit::IdleTimeout);
    assert_eq!(
        started.elapsed(),
        half * 3 + IDLE + crate::READ_DEADLINE_RECHECK
    );
}

#[tokio::test(start_paused = true)]
async fn an_unread_buffered_frame_does_not_count_as_idle() {
    let events = vec![
        (std::time::Duration::ZERO, WsMessage::Text("first".into())),
        (std::time::Duration::ZERO, WsMessage::Text("second".into())),
    ];
    let (pump, mut receiver) = ReadPump::new(delayed(events), Some(IDLE));
    let pump = tokio::spawn(pump.run());
    tokio::time::sleep(IDLE * 5).await;
    assert!(!pump.is_finished(), "a pump parked on reserve is not idle");
    assert!(matches!(receiver.recv().await, Some(Ok(Some(_)))));
    assert!(matches!(receiver.recv().await, Some(Ok(Some(_)))));
    let exit = pump.await.expect("pump task");
    assert_eq!(exit, ReadPumpExit::IdleTimeout);
}
