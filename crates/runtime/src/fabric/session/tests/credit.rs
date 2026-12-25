use super::*;

/// 洪泛类应用帧必须给控制面与 Resident call 留地板：扇出类对每个活成员各占一条信用，用户、会话与 Resident notify 由业务流量直接驱动，耗尽 256 条后 Presence 控制帧和 Resident 调用都会 Busy。
#[tokio::test]
async fn flood_prone_kinds_cannot_starve_control_and_call_credit() {
    for kind in [
        crate::fabric::types::KIND_BROADCAST,
        crate::fabric::types::KIND_BROADCAST_EVENT,
        crate::fabric::types::KIND_EVENT,
        crate::fabric::types::KIND_TASK_SETTLE,
        crate::fabric::types::KIND_CONNECTION_PUSH,
        crate::fabric::types::KIND_CONNECTION_EVENT,
        crate::fabric::types::KIND_PLUGIN_SESSION,
        crate::fabric::types::KIND_RESIDENT_NOTIFY,
    ] {
        assert_reserved_credit(kind);
    }
}

fn assert_reserved_credit(kind: u16) {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    // permit 必须一直持有：drop 会把信用还回去，边取边放永远走不到地板。
    let mut held = Vec::new();
    while let Ok(permit) = session.reserve_app(kind, 16) {
        held.push(permit);
        assert!(
            held.len() <= INITIAL_CREDIT as usize,
            "扇出必须在地板处停下"
        );
    }
    assert_eq!(held.len(), (INITIAL_CREDIT - BULK_CREDIT_FLOOR) as usize);
    assert!(
        session
            .reserve_ask(crate::fabric::types::KIND_RESIDENT_CALL, 16)
            .is_ok(),
        "Resident call 仍然拿得到地板内的信用"
    );
    assert!(
        session
            .reserve_app(crate::fabric::types::KIND_PRESENCE_PUT, 16)
            .is_ok(),
        "控制面仍然拿得到地板内的信用"
    );
    drop(held);
}

/// 对端 handler 挂起时在途 ask 一直占着信用，Presence 与 Task 控制帧仍要发得出去；Resident release 是 ask，同受 ask 份额约束。
#[test]
fn hung_remote_asks_leave_credit_for_control_tells() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let mut held = Vec::new();
    while let Ok(permit) = session.reserve_ask(crate::fabric::types::KIND_RESIDENT_CALL, 16) {
        held.push(permit);
    }
    assert_eq!(held.len(), (INITIAL_CREDIT - ASK_CREDIT_FLOOR) as usize);
    assert!(
        session
            .reserve_ask(crate::fabric::types::KIND_RESIDENT_RELEASE, 16)
            .is_err()
    );
    for control in [
        crate::fabric::types::KIND_PRESENCE_PUT,
        crate::fabric::types::KIND_PRESENCE_EVICT,
        crate::fabric::types::KIND_PRESENCE_SYNC,
        crate::fabric::types::KIND_TASK_EXECUTE,
        crate::fabric::types::KIND_TASK_CANCEL,
    ] {
        held.push(
            session
                .reserve_app(control, 16)
                .expect("ask 占满自己的份额后控制帧仍拿得到地板内的信用"),
        );
    }
    drop(held);
}

/// 长 ask 占满应用信用、大帧占满 8MiB 字节预算时，放置探针仍然发得出去；它自己也只有一条。
#[test]
fn placement_probes_keep_the_last_credit_and_skip_the_outbound_byte_budget() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let mut held = Vec::new();
    while let Ok(permit) = session.reserve_app(crate::fabric::types::KIND_RESIDENT_CALL, 16) {
        held.push(permit);
    }
    assert_eq!(held.len(), (INITIAL_CREDIT - PROBE_CREDIT_RESERVE) as usize);
    let rest = SESSION_APP_BYTES - session.outbound_app_budget.used();
    let _filled = session.outbound_app_budget.try_acquire(rest).unwrap();
    let probe = session
        .reserve_app(KIND_PLACEMENT_VIEW, 64)
        .expect("the probe keeps its reserved credit");
    assert!(matches!(
        session.reserve_app(KIND_PLACEMENT_VIEW, 64),
        Err(Reject::Busy)
    ));
    drop((probe, held));
}

struct RecordTells(Mutex<Vec<(u16, usize)>>);

impl MailboxHandler for RecordTells {
    fn on_tell(&self, envelope: Envelope) {
        self.0.lock().push((envelope.kind, envelope.payload.len()));
    }

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Ok(Bytes::new()) })
    }
}

fn tell_frame(kind: u16, payload: usize) -> Bytes {
    encode(&Frame::Tell(
        EnvelopeParts::plain(Envelope {
            id: 1,
            corr: 0,
            kind,
            dest: crate::fabric::types::Dest::Node(NodeId(1)),
            payload: Bytes::from(vec![0; payload]),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        })
        .unwrap(),
    ))
}

/// 接收端字节预算被排队的大 ask 占满时，只有固定长度的放置探针免计字节，冒用 kind 的其他大小照常被拒。
#[tokio::test]
async fn only_well_formed_placement_probes_skip_a_full_inbound_byte_budget() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let _filled = session
        .inbound_app_budget
        .try_acquire(SESSION_APP_BYTES)
        .unwrap();
    let handler = Arc::new(RecordTells(Mutex::new(Vec::new())));
    let (mut input, output) = sealed_pipe(BATCH_BYTES);
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let task = tokio::spawn(reader(
        session.clone(),
        output,
        handler.clone(),
        ask_handlers,
    ));
    for (kind, payload) in [
        (KIND_PLACEMENT_VIEW, PLACEMENT_PROBE_PAYLOAD + 1),
        (40, 1),
        (KIND_PLACEMENT_VIEW, PLACEMENT_PROBE_PAYLOAD),
    ] {
        input
            .write_contiguous(&tell_frame(kind, payload))
            .await
            .unwrap();
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while handler.0.lock().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("the probe was routed");
    assert_eq!(
        *handler.0.lock(),
        vec![(KIND_PLACEMENT_VIEW, PLACEMENT_PROBE_PAYLOAD)]
    );
    assert_eq!(session.metrics.inbound_drop_count(InboundDrop::Busy), 2);
    assert_eq!(session.metrics.inbound_drop_total(), 2);
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}

struct ImmediateAsk;

impl MailboxHandler for ImmediateAsk {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(
        &self,
        _envelope: Envelope,
    ) -> Pin<Box<dyn Future<Output = Result<Bytes, AskHandlerError>> + Send>> {
        Box::pin(async { Ok(Bytes::new()) })
    }
}

fn ask_frame(corr: u128) -> Bytes {
    encode(&Frame::Ask(
        EnvelopeParts::plain(Envelope {
            id: corr,
            corr,
            kind: 40,
            dest: crate::fabric::types::Dest::Node(NodeId(1)),
            payload: Bytes::new(),
            want_ack: false,
            source: None,
            source_generation: None,
            route_applied: false,
            trace: None,
        })
        .unwrap(),
    ))
}

/// 对端调用方超时后会拿归还的信用继续发 Ask；信用若在 Reply 入队时归还，链路慢于 handler 时排队的 Reply 会越过信用窗口涨到 REPLY_Q，reader 随即拆掉 session。
#[tokio::test]
async fn remote_ask_credit_returns_only_after_its_reply_leaves_the_queue() {
    let harness = writer_harness(usize::MAX);
    let session = harness.session.clone();
    let ask_handlers = Arc::new(Semaphore::new(crate::fabric::types::ASK_SLOTS));
    let (mut input, output) = sealed_pipe(BATCH_BYTES);
    let task = tokio::spawn(reader(
        session.clone(),
        output,
        Arc::new(ImmediateAsk),
        ask_handlers,
    ));
    for corr in 1..=u128::from(INITIAL_CREDIT) {
        input.write_contiguous(&ask_frame(corr)).await.unwrap();
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while harness.reply_rx.len() < INITIAL_CREDIT as usize {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("every ask was answered");
    assert_eq!(session.credit_return.pending(), 0);
    assert!(!session.is_closed());
    assert_eq!(harness.reply_rx.drain().count(), INITIAL_CREDIT as usize);
    assert_eq!(session.credit_return.pending(), INITIAL_CREDIT);
    drop(input);
    task.await.unwrap();
    session.shutdown().await;
}
