use super::*;

async fn fill_ack_queue(session: &Session) {
    for id in 0..(CTRL_Q * ACK_BATCH_IDS) as u128 {
        session
            .queue_ack(id, session.credit_return.lease())
            .await
            .expect("the ack queue has room");
    }
}

/// ack 队列满时 reader 停在 `queue_ack` 上；暂停切换共用 `close_notify` 唤醒，不能被当成 session 关闭。
#[tokio::test]
async fn a_pause_toggle_while_the_ack_queue_is_full_keeps_the_ack_pending() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let ack_rx = harness.ack_rx.clone();
    fill_ack_queue(&session).await;
    let blocked = {
        let session = session.clone();
        tokio::spawn(async move {
            let credit = session.credit_return.lease();
            session.queue_ack(u128::MAX, credit).await
        })
    };
    tokio::task::yield_now().await;
    for pause in [true, false, true, false] {
        session.pause_app(pause);
        tokio::task::yield_now().await;
    }
    assert!(
        !blocked.is_finished(),
        "a pause toggle settled the pending ack"
    );

    ack_rx.recv_async().await.expect("drain one ack");
    blocked
        .await
        .unwrap()
        .expect("the ack is queued once room frees up");
    assert!(!session.is_closed());
}

#[tokio::test]
async fn closing_the_session_releases_a_reader_blocked_on_the_ack_queue() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let _ack_rx = harness.ack_rx.clone();
    fill_ack_queue(&session).await;
    let blocked = {
        let session = session.clone();
        tokio::spawn(async move {
            let credit = session.credit_return.lease();
            session.queue_ack(u128::MAX, credit).await
        })
    };
    tokio::task::yield_now().await;
    session.close(CloseReason::Shutdown);
    let result = tokio::time::timeout(Duration::from_secs(1), blocked)
        .await
        .expect("close woke the blocked ack");
    assert_eq!(result.unwrap(), Err(()));
}

struct IgnoreMail;

impl MailboxHandler for IgnoreMail {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Ok(Bytes::new()) })
    }
}

fn acked_tell_frame(id: u128) -> Bytes {
    encode(&Frame::Tell(
        EnvelopeParts::plain(Envelope {
            id,
            corr: 0,
            kind: 40,
            dest: crate::types::Dest::Node(NodeId(1)),
            payload: Bytes::new(),
            want_ack: true,
            source: None,
            source_generation: None,
            route_applied: false,
        })
        .unwrap(),
    ))
}

/// 返回 (累计 ack 条数, 累计信用) 的序列，按写出顺序每遇到一帧 Credit 记一次。
fn credit_after_acks(bytes: &[u8]) -> Vec<(usize, u32)> {
    let mut input = bytes;
    let mut buffer = BytesMut::new();
    let (mut acked, mut credited) = (0usize, 0u32);
    let mut points = Vec::new();
    while !input.is_empty() || !buffer.is_empty() {
        let rest = read_frame(&mut input, &mut buffer)
            .now_or_never()
            .expect("in-memory read is ready")
            .expect("complete frame");
        match decode_rest(rest).expect("valid frame") {
            Frame::AckBatch(ids) => acked += ids.len(),
            Frame::Credit(count) => {
                credited += count;
                points.push((acked, credited));
            }
            _ => {}
        }
    }
    points
}

/// 发送端在 AckBatch 到达前一直占着 ack 槽；接收端先还信用的话，守信用的对端也会越过按 peer 份额。
/// 同步执行完的 acked tell 也必须等它的 ack 写出后，信用才出现在 Credit 帧里。
#[tokio::test]
async fn acked_tell_credit_is_written_only_after_its_ack() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let ack_rx = harness.ack_rx.clone();
    let (mut input, output) = tokio::io::duplex(BATCH_BYTES);
    let ask_handlers = Arc::new(Semaphore::new(crate::types::ASK_SLOTS));
    let reader_task = tokio::spawn(reader(
        session.clone(),
        output,
        Arc::new(IgnoreMail),
        ask_handlers,
    ));
    for id in 1..=u128::from(INITIAL_CREDIT) {
        input.write_all(&acked_tell_frame(id)).await.unwrap();
    }
    tokio::time::timeout(Duration::from_secs(1), async {
        while ack_rx.len() < INITIAL_CREDIT as usize {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("every acked tell was admitted");
    assert_eq!(
        session.credit_return.pending(),
        0,
        "credit returned before the ack left the queue"
    );

    let (session, writes, writer_task) = start_writer(harness);
    tokio::time::timeout(Duration::from_secs(1), async {
        while credit_after_acks(&writes.lock().bytes)
            .last()
            .is_none_or(|&(_, credited)| credited < INITIAL_CREDIT)
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("all credit was returned");
    for (acked, credited) in credit_after_acks(&writes.lock().bytes) {
        assert!(
            credited as usize <= acked,
            "Credit {credited} was written with only {acked} acks ahead of it"
        );
    }
    drop(input);
    reader_task.await.unwrap();
    stop_writer(session, writer_task).await;
}
