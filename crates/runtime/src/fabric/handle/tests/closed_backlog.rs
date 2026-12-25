use super::*;
use crate::fabric::metrics::InboundDrop;

const QUEUED_TELLS: u64 = 3;

async fn wait_until(label: &str, condition: impl Fn() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !condition() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("{label}"));
}

/// 接收端暂停消费，让一条 Ask 和几条已回过 Ack 的 Tell 停在入站队列里，再交给调用方结束 sender。
async fn queue_ask_then_acked_tells(
    sender: &FabricHandle,
    receiver: &FabricHandle,
) -> tokio::task::JoinHandle<Result<Bytes, AskError>> {
    let peer = receiver.local_id();
    receiver.pause_all_peers(true);
    let ask_sender = sender.clone();
    let ask = tokio::spawn(async move {
        ask_sender
            .ask(
                Dest::Node(peer),
                40,
                Bytes::from_static(b"queued-ask"),
                Duration::from_secs(5),
            )
            .await
    });
    wait_until("the Ask never reached the paused receiver", || {
        receiver
            .metrics()
            .remote_ask_in_flight
            .load(Ordering::Relaxed)
            == 1
    })
    .await;
    for _ in 0..QUEUED_TELLS {
        sender
            .tell_acked(
                Dest::Node(peer),
                40,
                Bytes::from_static(b"queued-tell"),
                Duration::from_secs(5),
            )
            .await
            .expect("a queued Tell is acked once it is in the inbound queue");
    }
    ask
}

/// 对端发完 Departing 再断开，说明它已把排队的帧按序写完：已回 Ack 的 Tell 必须照常路由，排队的 Ask 跳过执行并计入 `session_closed`，不能随 session 一起无声消失。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_tells_still_route_after_the_peer_departs() {
    let handler = CountingHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let ask = queue_ask_then_acked_tells(&sender, &receiver).await;
    assert_eq!(handler.tells.load(Ordering::Relaxed), 0);

    sender.shutdown().await;
    wait_until("queued Tells were not routed after the departure", || {
        handler.tells.load(Ordering::Relaxed) == QUEUED_TELLS
    })
    .await;
    wait_until("the queued Ask was not counted", || {
        receiver
            .metrics()
            .inbound_drop_count(InboundDrop::SessionClosed)
            == 1
    })
    .await;
    assert_eq!(receiver.metrics().inbound_drop_total(), 1);
    assert!(ask.await.expect("Ask task").is_err());
    assert!(
        receiver
            .render_metrics()
            .contains("kxed_fabric_inbound_drop_total{reason=\"session_closed\"} 1")
    );
    receiver.shutdown().await;
}

/// 没有 Departing 的断开分不清对端写到了哪里，排队的帧一律不执行，全部计入 `session_closed`。
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn queued_frames_are_counted_when_the_peer_crashes() {
    let handler = CountingHandler::new();
    let (sender, receiver) = tcp_pair(CountingHandler::new(), handler.clone())
        .await
        .unwrap();
    let ask = queue_ask_then_acked_tells(&sender, &receiver).await;

    sender.emergency_stop();
    wait_until("queued frames were not counted after the crash", || {
        receiver
            .metrics()
            .inbound_drop_count(InboundDrop::SessionClosed)
            == QUEUED_TELLS + 1
    })
    .await;
    assert_eq!(handler.tells.load(Ordering::Relaxed), 0);
    assert!(!receiver.has_peer_departed(sender.local_id()));
    assert!(ask.await.expect("Ask task").is_err());
    receiver.shutdown().await;
}
