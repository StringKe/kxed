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
    use crate::types::KIND_EVENT;
    let cap = Arc::new(CaptureDest {
        got: std::sync::Mutex::new(Vec::new()),
    });
    let (a, b) = tcp_pair(CountingHandler::new(), cap.clone()).await.unwrap();
    a.tell(
        Dest::Topic(crate::TopicId(Bytes::from_static(b"Ping"))),
        KIND_EVENT,
        Bytes::from_static(b"x"),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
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
        assert!(g
            .iter()
            .any(|env| matches!(&env.dest, Dest::Topic(t) if t.0.as_ref() == b"Ping")));
    }
    a.shutdown().await;
    b.shutdown().await;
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
            Dest::Topic(crate::TopicId(Bytes::from_static(b"events"))),
            crate::types::KIND_BROADCAST_EVENT,
            tag,
            Bytes::from(vec![7_u8; crate::MAX_PAYLOAD]),
        )
        .expect("tagged Event at payload boundary");
    tokio::time::timeout(Duration::from_secs(2), async {
        while capture.got.lock().unwrap().is_empty() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("tagged Event delivery");
    {
        let envelopes = capture.got.lock().unwrap();
        assert_eq!(envelopes[0].corr.to_le_bytes(), tag);
        assert_eq!(envelopes[0].payload.len(), crate::MAX_PAYLOAD);
    }
    sender.shutdown().await;
    receiver.shutdown().await;
}
