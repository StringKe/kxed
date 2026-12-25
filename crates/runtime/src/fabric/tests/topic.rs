use super::*;

struct CaptureDest {
    got: std::sync::Mutex<Vec<Envelope>>,
}

impl MailboxHandler for CaptureDest {
    fn on_tell(&self, env: Envelope) {
        self.got.lock().unwrap().push(env);
    }
    fn on_ask(
        &self,
        env: Envelope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Bytes, AskHandlerError>> + Send>>
    {
        Box::pin(async move { Ok(env.payload) })
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn topic_tell_keeps_dest_on_peer() {
    use crate::fabric::types::KIND_EVENT;
    let cap = Arc::new(CaptureDest {
        got: std::sync::Mutex::new(Vec::new()),
    });
    let (a, b) = tcp_pair(CountingHandler::new(), cap.clone()).await.unwrap();
    a.tell(
        Dest::Topic(crate::fabric::TopicId(Bytes::from_static(b"Ping"))),
        KIND_EVENT,
        Bytes::from_static(b"x"),
    )
    .unwrap();
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if cap
                .got
                .lock()
                .unwrap()
                .iter()
                .any(|env| matches!(env.dest, Dest::Topic(_)))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("topic dest");
    {
        let g = cap.got.lock().unwrap();
        assert!(
            g.iter()
                .any(|env| matches!(&env.dest, Dest::Topic(t) if t.0.as_ref() == b"Ping"))
        );
    }
    a.shutdown().await;
    b.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn topic_tell_with_builds_the_frame_only_when_a_peer_can_receive_it() {
    use crate::fabric::types::KIND_EVENT;
    use std::sync::atomic::Ordering::Relaxed;
    let topic = || crate::fabric::TopicId(Bytes::from_static(b"Ping"));
    let alone = crate::fabric::FabricHandle::local_only(CountingHandler::new()).await;
    let before = alone.metrics().tell_ok.load(Relaxed);
    let result = alone.tell_topic_with(topic(), KIND_EVENT, 1, || {
        panic!("a process without peers must not build the topic frame")
    });
    assert_eq!(result, Ok(()));
    assert_eq!(alone.metrics().tell_ok.load(Relaxed), before + 1);
    alone.shutdown().await;

    let capture = Arc::new(CaptureDest {
        got: std::sync::Mutex::new(Vec::new()),
    });
    let (sender, receiver) = tcp_pair(CountingHandler::new(), capture.clone())
        .await
        .unwrap();
    let mut built = 0;
    sender
        .tell_topic_with(topic(), KIND_EVENT, 1, || {
            built += 1;
            Ok(Bytes::from_static(b"x"))
        })
        .unwrap();
    assert_eq!(built, 1);
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while capture.got.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("topic frame delivery");
    assert_eq!(capture.got.lock().unwrap()[0].payload.as_ref(), b"x");
    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tagged_event_preserves_full_payload_over_tcp() {
    let capture = Arc::new(CaptureDest {
        got: std::sync::Mutex::new(Vec::new()),
    });
    let (sender, receiver) = tcp_pair(CountingHandler::new(), capture.clone())
        .await
        .unwrap();
    let tag = [19_u8; 16];
    sender
        .tell_tagged(
            Dest::Topic(crate::fabric::TopicId(Bytes::from_static(b"events"))),
            crate::fabric::types::KIND_BROADCAST_EVENT,
            tag,
            Bytes::from(vec![7_u8; crate::fabric::MAX_PAYLOAD]),
        )
        .expect("tagged Event at payload boundary");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while capture.got.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("tagged Event delivery");
    {
        let envelopes = capture.got.lock().unwrap();
        assert_eq!(envelopes[0].corr.to_le_bytes(), tag);
        assert_eq!(envelopes[0].payload.len(), crate::fabric::MAX_PAYLOAD);
    }
    sender.shutdown().await;
    receiver.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tag_on_a_non_event_kind_is_rejected_before_the_peer_session() {
    let capture = Arc::new(CaptureDest {
        got: std::sync::Mutex::new(Vec::new()),
    });
    let (sender, receiver) = tcp_pair(CountingHandler::new(), capture.clone())
        .await
        .unwrap();
    let peer = Dest::Node(receiver.local_id());
    assert_eq!(
        sender.tell_tagged(
            peer.clone(),
            crate::fabric::types::KIND_EVENT,
            [3; 16],
            Bytes::from_static(b"tagged"),
        ),
        Err(Reject::NoRoute)
    );
    sender
        .tell(
            peer,
            crate::fabric::types::KIND_EVENT,
            Bytes::from_static(b"after"),
        )
        .expect("session stays open");
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while capture.got.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("delivery after the rejected tag");
    {
        let envelopes = capture.got.lock().unwrap();
        assert_eq!(envelopes.len(), 1);
        assert_eq!(envelopes[0].payload.as_ref(), b"after");
    }
    assert_eq!(sender.session_count(), 1);
    sender.shutdown().await;
    receiver.shutdown().await;
}
