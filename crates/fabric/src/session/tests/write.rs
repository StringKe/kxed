use super::*;
use crate::session::write::FrameSet;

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
async fn single_frame_waits_for_one_millisecond_deadline() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"one"))
        .unwrap();
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());

    tokio::time::advance(Duration::from_micros(999)).await;
    tokio::task::yield_now().await;
    assert!(writes.lock().bytes.is_empty());
    tokio::time::advance(Duration::from_micros(1)).await;
    wait_until(|| !writes.lock().bytes.is_empty()).await;
    assert_eq!(writes.lock().bytes, b"one");
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn thirty_two_frames_flush_without_advancing_time() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    for _ in 0..BATCH_FRAMES - 1 {
        session
            .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"x"))
            .unwrap();
    }
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());
    let now = tokio::time::Instant::now();

    session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"x"))
        .unwrap();
    wait_until(|| !writes.lock().calls.is_empty()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(writes.lock().calls[0].len(), BATCH_FRAMES);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn eight_kib_flushes_without_advancing_time() {
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    session
        .enqueue_app(
            crate::types::KIND_RESIDENT_CALL,
            Bytes::from(vec![b'a'; BATCH_BYTES - 1]),
        )
        .unwrap();
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());
    let now = tokio::time::Instant::now();

    session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"b"))
        .unwrap();
    wait_until(|| !writes.lock().calls.is_empty()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(writes.lock().bytes.len(), BATCH_BYTES);
    stop_writer(session, task).await;
}

#[tokio::test]
async fn vectored_writer_handles_partial_writes() {
    let mut harness = writer_harness(3);
    let frames = [Bytes::from_static(b"abcd"), Bytes::from_static(b"efghi")];
    write_vectored_all(&mut harness.writer, &frames)
        .await
        .unwrap();
    assert_eq!(harness.writes.lock().bytes, b"abcdefghi");
    assert!(harness.writes.lock().calls.len() >= 3);
}

#[tokio::test(start_paused = true)]
async fn due_credit_is_separate_and_replies_bypass_a_full_application_queue() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    for _ in 0..BATCH_FRAMES {
        enqueue_reply(&harness.session, Bytes::from_static(b"reply")).await;
    }
    for _ in 0..APP_INBOUND {
        harness
            .session
            .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"app"))
            .unwrap();
    }
    let credit = encode(&Frame::Credit(CREDIT_BATCH));
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() >= 2).await;

    {
        let state = writes.lock();
        assert_eq!(state.calls[0][0], credit);
        assert_eq!(state.calls[0].len(), 1);
        assert_eq!(state.calls[1].len(), BATCH_FRAMES);
        assert!(state.calls[1].iter().all(|frame| frame == b"reply"));
    }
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
    assert_eq!(writes.lock().calls[1].len(), BATCH_FRAMES - 1);
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn a_single_ask_flushes_its_preceding_tell_without_waiting_for_a_timer() {
    use crate::types::{Envelope, EnvelopeParts};
    let (session, writes, task) = start_writer(writer_harness(usize::MAX));
    session
        .enqueue_app(
            crate::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"tell"),
        )
        .unwrap();
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert!(writes.lock().bytes.is_empty());
    let frame = Frame::Ask(
        EnvelopeParts::plain(Envelope {
            id: 1,
            corr: 1,
            kind: crate::types::KIND_RESIDENT_CALL,
            dest: crate::types::Dest::Node(NodeId(2)),
            payload: Bytes::from_static(b"request"),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
        })
        .unwrap(),
    );
    let encoded = encode(&frame);
    let now = tokio::time::Instant::now();
    session
        .enqueue_wire(
            crate::types::KIND_RESIDENT_CALL,
            crate::codec::encode_wire(frame),
        )
        .unwrap();
    wait_until(|| !writes.lock().bytes.is_empty()).await;
    assert_eq!(tokio::time::Instant::now(), now);
    assert_eq!(&writes.lock().bytes[..4], b"tell");
    assert_eq!(&writes.lock().bytes[4..], encoded.as_ref());
    session
        .enqueue_app(
            crate::types::KIND_RESIDENT_CALL,
            Bytes::from_static(b"tail"),
        )
        .unwrap();
    wait_until(|| session.app_q_len.load(Ordering::Relaxed) == 0).await;
    assert_eq!(writes.lock().bytes.len(), 4 + encoded.len());
    tokio::time::advance(Duration::from_millis(1)).await;
    wait_until(|| writes.lock().bytes.len() == 8 + encoded.len()).await;
    stop_writer(session, task).await;
}

#[tokio::test(start_paused = true)]
async fn ask_cancel_control_precedes_credit_and_application_frames() {
    let harness = writer_harness(usize::MAX);
    harness.session.release_credit(CREDIT_BATCH);
    harness
        .session
        .enqueue_app(crate::types::KIND_RESIDENT_CALL, Bytes::from_static(b"app"))
        .unwrap();
    harness.session.queue_ask_cancel(9);
    let cancel = encode(&Frame::CancelAsk { corr: 9 });
    let credit = encode(&Frame::Credit(CREDIT_BATCH));
    let (session, writes, task) = start_writer(harness);
    wait_until(|| writes.lock().calls.len() >= 2).await;
    {
        let state = writes.lock();
        assert_eq!(state.calls[0], vec![cancel.to_vec()]);
        assert_eq!(state.calls[1], vec![credit.to_vec()]);
    }
    stop_writer(session, task).await;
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
