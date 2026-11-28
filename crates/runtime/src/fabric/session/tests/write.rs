use super::*;
use crate::fabric::session::write::FrameSet;

#[test]
fn reply_capacity_exhaustion_is_nonblocking() {
    let harness = writer_harness(usize::MAX);
    let mut permits = Vec::with_capacity(REPLY_Q);
    for _ in 0..REPLY_Q {
        permits.push(harness.session.try_reserve_reply().unwrap());
    }
    assert!(matches!(
        harness.session.try_reserve_reply(),
        Err(Reject::Busy)
    ));
}

#[tokio::test(start_paused = true)]
async fn a_single_frame_flushes_without_advancing_time() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    let now = tokio::time::Instant::now();
    session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"one"),
        )
        .unwrap();
    wait_until(|| !writes.lock().plain().is_empty()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(writes.lock().plain(), b"one");
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn adjacent_producer_polls_share_one_write_without_a_timer() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let writes = harness.writes.clone();
    session.enqueue_app(40, Bytes::from_static(b"a")).unwrap();
    let mut task = Box::pin(writer(
        harness.session,
        harness.writer,
        harness.app_rx,
        harness.reply_rx,
        harness.ack_rx,
        harness.cancel_rx,
    ));
    let now = tokio::time::Instant::now();
    assert!(futures_util::poll!(task.as_mut()).is_pending());
    assert!(writes.lock().calls.is_empty());
    session.enqueue_app(40, Bytes::from_static(b"b")).unwrap();
    assert!(futures_util::poll!(task.as_mut()).is_pending());
    assert!(writes.lock().calls.is_empty());
    assert!(futures_util::poll!(task.as_mut()).is_pending());
    assert_eq!(writes.lock().plain(), b"ab");
    assert_eq!(writes.lock().calls.len(), 1);
    assert_eq!(tokio::time::Instant::now(), now);
    session.close(CloseReason::Shutdown);
    task.await;
}

#[tokio::test(start_paused = true)]
async fn thirty_two_frames_flush_without_advancing_time() {
    let harness = writer_harness(usize::MAX);
    for _ in 0..BATCH_FRAMES + 1 {
        harness
            .session
            .enqueue_app(
                crate::fabric::types::KIND_RESIDENT_CALL,
                Bytes::from_static(b"x"),
            )
            .unwrap();
    }
    let now = tokio::time::Instant::now();
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() == 2).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(
        writes.lock().plain_calls(),
        [vec![b'x'; BATCH_FRAMES], b"x".to_vec()]
    );
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn byte_limit_splits_ready_frames_without_advancing_time() {
    let harness = writer_harness(usize::MAX);
    harness
        .session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from(vec![b'a'; BATCH_BYTES - 1]),
        )
        .unwrap();
    let now = tokio::time::Instant::now();
    harness
        .session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"b"),
        )
        .unwrap();
    harness
        .session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"c"),
        )
        .unwrap();
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() == 2).await;
    assert_eq!(tokio::time::Instant::now(), now);
    let calls = writes.lock().plain_calls();
    assert_eq!(calls[0].len(), BATCH_BYTES);
    assert_eq!(calls[1], b"c");
    stop_writer(session, task).await;
}

#[tokio::test]
async fn record_writer_handles_partial_writes() {
    let mut harness = writer_harness(3);
    let frames = vec![
        WireFrame::contiguous(Bytes::from_static(b"abcd")),
        WireFrame::contiguous(Bytes::from_static(b"efghi")),
    ];
    harness.writer.write_frames(&frames).await.unwrap();
    assert_eq!(harness.writes.lock().plain(), b"abcdefghi");
    assert!(harness.writes.lock().calls.len() >= 3);
}

/// 超过单条 record 上限的批次拆成多条 record，接收端按序解回完整明文。
#[tokio::test]
async fn a_batch_larger_than_one_record_round_trips_across_records() {
    let (mut writer, mut reader) = sealed_pipe(4 * MAX_RECORD_PLAIN);
    let payload = vec![7u8; crate::fabric::types::MAX_PAYLOAD];
    let frame = encode(&Frame::Tell(
        EnvelopeParts::plain(Envelope {
            id: 1,
            corr: 0,
            kind: 40,
            dest: crate::fabric::types::Dest::Node(NodeId(2)),
            payload: Bytes::from(payload.clone()),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        })
        .unwrap(),
    ));
    assert!(frame.len() > MAX_RECORD_PLAIN);
    let frames = vec![
        WireFrame::contiguous(frame.clone()),
        WireFrame::contiguous(frame),
    ];
    let write = tokio::spawn(async move { writer.write_frames(&frames).await });
    for _ in 0..2 {
        match decode_rest(reader.read_frame().await.unwrap()) {
            Ok(Frame::Tell(parts)) => {
                assert_eq!(parts.envelope().payload.as_ref(), payload.as_slice())
            }
            other => panic!("unexpected frame {other:?}"),
        }
    }
    write.await.unwrap().unwrap();
}

#[tokio::test(start_paused = true)]
async fn due_credit_is_separate_and_replies_bypass_a_full_application_queue() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    for _ in 0..BATCH_FRAMES {
        enqueue_reply(&harness.session, Bytes::from_static(b"reply")).await;
    }
    for _ in 0..APP_INBOUND - PROBE_CREDIT_RESERVE as usize {
        harness
            .session
            .enqueue_app(
                crate::fabric::types::KIND_RESIDENT_CALL,
                Bytes::from_static(b"app"),
            )
            .unwrap();
    }
    harness
        .session
        .enqueue_app(KIND_PLACEMENT_VIEW, Bytes::from_static(b"app"))
        .unwrap();
    let credit = encode(&Frame::Credit(CREDIT_BATCH));
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() >= 3).await;

    let calls = writes.lock().plain_calls();
    assert_eq!(calls[0], credit);
    assert_eq!(calls[1], b"reply".repeat(BATCH_FRAMES));
    assert_eq!(calls[2], credit);
    assert_eq!(session.credit_return.pending(), 0);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn reply_tail_flushes_without_a_timer_after_due_credit() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    for _ in 0..BATCH_FRAMES - 1 {
        enqueue_reply(&harness.session, Bytes::from_static(b"reply")).await;
    }
    let now = tokio::time::Instant::now();
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() == 2).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(
        writes.lock().plain_calls()[1],
        b"reply".repeat(BATCH_FRAMES - 1)
    );
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn a_single_ask_flushes_its_preceding_tell_without_waiting_for_a_timer() {
    use crate::fabric::types::{Envelope, EnvelopeParts};
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"tell"),
        )
        .unwrap();
    wait_until(|| writes.lock().plain() == b"tell").await;
    let frame = Frame::Ask(
        EnvelopeParts::plain(Envelope {
            id: 1,
            corr: 1,
            kind: crate::fabric::types::KIND_RESIDENT_CALL,
            dest: crate::fabric::types::Dest::Node(NodeId(2)),
            payload: Bytes::from_static(b"request"),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        })
        .unwrap(),
    );
    let encoded = encode(&frame);
    let now = tokio::time::Instant::now();
    session
        .enqueue_wire(
            crate::fabric::types::KIND_RESIDENT_CALL,
            crate::fabric::codec::encode_wire(frame),
        )
        .unwrap();
    wait_until(|| writes.lock().plain().len() == 4 + encoded.len()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(&writes.lock().plain()[..4], b"tell");
    assert_eq!(&writes.lock().plain()[4..], encoded.as_ref());
    session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"tail"),
        )
        .unwrap();
    wait_until(|| writes.lock().plain().len() == 8 + encoded.len()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn ask_cancel_control_precedes_credit_and_application_frames() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    harness
        .session
        .enqueue_app(
            crate::fabric::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"app"),
        )
        .unwrap();
    harness.session.queue_ask_cancel(9);
    let cancel = encode(&Frame::CancelAsk { corr: 9 });
    let credit = encode(&Frame::Credit(CREDIT_BATCH));
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() >= 2).await;
    let calls = writes.lock().plain_calls();
    assert_eq!(calls[0], cancel);
    assert_eq!(calls[1], credit);
    stop_writer(session, task).await;
}

struct BrokenWriter;

impl AsyncWrite for BrokenWriter {
    fn poll_write(
        self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
        _input: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        Poll::Ready(Err(std::io::ErrorKind::BrokenPipe.into()))
    }

    fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }

    fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        Poll::Ready(Ok(()))
    }
}

#[tokio::test]
async fn a_write_failure_closes_the_session_with_a_counted_reason() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    session
        .enqueue_app(40, Bytes::from_static(b"lost"))
        .unwrap();
    writer(
        harness.session,
        RecordWriter::new(BrokenWriter, harness.sender),
        harness.app_rx,
        harness.reply_rx,
        harness.ack_rx,
        harness.cancel_rx,
    )
    .await;
    assert!(session.is_closed());
    session.close(CloseReason::Shutdown);
    let metrics = session.metrics.render(&[]);
    assert!(metrics.contains("kxed_fabric_session_close_total{reason=\"write_error\"} 1"));
    assert!(metrics.contains("kxed_fabric_session_close_total{reason=\"shutdown\"} 0"));
}

#[test]
fn ask_cancel_is_inserted_before_an_already_full_application_batch() {
    let mut batch = WriteBatch::new();
    for _ in 0..BATCH_FRAMES {
        batch.push_app(WireFrame::contiguous(Bytes::from_static(b"app")));
    }
    let (sender, receiver) = bounded(1);
    sender.try_send(9).unwrap();
    assert!(drain_cancels(&mut batch, &receiver));
    assert_eq!(
        batch.frame(0).segment(0),
        &encode(&Frame::CancelAsk { corr: 9 })
    );
}
