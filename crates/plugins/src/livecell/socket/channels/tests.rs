use super::*;

fn chunk(id: &str, index: usize, total: usize) -> String {
    serde_json::json!({ "$kxed": "chunk", "id": id, "index": index, "total": total, "encoding": "base64", "data": "AA==" }).to_string()
}

fn drain(receiver: &mut ChannelReceiver) -> Vec<Vec<String>> {
    let mut received = Vec::new();
    while let Ok(message) = receiver.frames.try_recv() {
        received.push(message.into_iter().collect());
    }
    received
}

#[tokio::test]
async fn chunked_pushes_reach_the_socket_only_as_one_whole_message() {
    let channels = Arc::new(LivecellChannels::new(4, Arc::new(LivecellMetrics::new())));
    let (registration, mut receiver) = channels.register().unwrap();
    channels.deliver(registration.channel(), chunk("a", 1, 2));
    assert!(receiver.frames.try_recv().is_err());
    channels.deliver(registration.channel(), chunk("a", 0, 2));
    let delivered = drain(&mut receiver);
    assert_eq!(delivered.len(), 1);
    assert_eq!(delivered[0].len(), 2);
    assert!(!receiver.take_lagged());
}

#[tokio::test]
async fn an_overflowing_push_is_dropped_whole_and_raises_the_lagged_flag() {
    let channels = Arc::new(LivecellChannels::new(4, Arc::new(LivecellMetrics::new())));
    let (registration, mut receiver) = channels.register().unwrap();
    for index in 0..CHANNEL_BUFFER {
        channels.deliver(registration.channel(), format!("{{\"n\":{index}}}"));
    }
    channels.deliver(registration.channel(), chunk("big", 0, 2));
    channels.deliver(registration.channel(), chunk("big", 1, 2));
    let received = drain(&mut receiver);
    assert_eq!(received.len(), CHANNEL_BUFFER);
    assert!(received.iter().all(|message| message.len() == 1));
    assert!(receiver.take_lagged());
    assert!(!receiver.take_lagged());
}

#[tokio::test]
async fn queued_bytes_up_to_the_channel_limit_are_admitted_and_one_more_is_dropped() {
    let metrics = Arc::new(LivecellMetrics::new());
    let channels = Arc::new(LivecellChannels::new(4, metrics.clone()));
    let (registration, mut receiver) = channels.register().unwrap();
    let channel = registration.channel();
    channels.deliver(channel, "x".repeat(MAX_CHANNEL_BYTES - 16));
    channels.deliver(channel, "y".repeat(16));
    assert!(!receiver.take_lagged());
    assert!(
        metrics
            .render()
            .contains("kxed_livecell_push_drop_total{reason=\"channel\"} 0")
    );
    channels.deliver(channel, "z".to_string());
    assert!(receiver.take_lagged());
    assert!(
        metrics
            .render()
            .contains("kxed_livecell_push_drop_total{reason=\"channel\"} 1")
    );
    let received = drain(&mut receiver);
    assert_eq!(received.len(), 2);
    assert_eq!(received[1], vec!["y".repeat(16)]);

    channels.deliver(channel, "z".to_string());
    assert!(!receiver.take_lagged());
    assert_eq!(drain(&mut receiver), vec![vec!["z".to_string()]]);
}

#[tokio::test]
async fn pending_chunks_count_toward_the_channel_limit() {
    let channels = Arc::new(LivecellChannels::new(4, Arc::new(LivecellMetrics::new())));
    let (registration, mut receiver) = channels.register().unwrap();
    let channel = registration.channel();
    channels.deliver(channel, "x".repeat(MAX_CHANNEL_BYTES));
    channels.deliver(channel, chunk("late", 0, 2));
    channels.deliver(channel, chunk("late", 1, 2));
    assert!(receiver.take_lagged());
    assert_eq!(drain(&mut receiver).len(), 1);
}

#[tokio::test]
async fn an_empty_channel_admits_one_message_over_the_limit() {
    let channels = Arc::new(LivecellChannels::new(4, Arc::new(LivecellMetrics::new())));
    let (registration, mut receiver) = channels.register().unwrap();
    channels.deliver(registration.channel(), "x".repeat(MAX_CHANNEL_BYTES + 1));
    assert!(!receiver.take_lagged());
    assert_eq!(drain(&mut receiver).len(), 1);
}
