use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio_util::codec::{Framed, LinesCodec};

use super::super::*;

#[derive(Clone, Copy)]
struct LineCorrelator;

impl TcpFrameCorrelator<String, String> for LineCorrelator {
    type Id = u64;

    fn request_id(&self, request: &String) -> Option<Self::Id> {
        request
            .strip_prefix("REQ:")
            .and_then(|rest| rest.split(':').next())
            .and_then(|id| id.parse().ok())
    }

    fn response_id(&self, response: &String) -> Option<Self::Id> {
        response
            .strip_prefix("RESP:")
            .and_then(|rest| rest.split(':').next())
            .and_then(|id| id.parse().ok())
    }
}

const HARD_TIMEOUT: Duration = kxed_core::testing::EVENT_LIMIT;

#[tokio::test]
async fn tcp_window_one_reclaims_identically_on_timeout_and_external_cancel_when_grace_zero() {
    tokio::time::timeout(HARD_TIMEOUT, async {
        for abort in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let (seen_tx, seen_rx) = oneshot::channel();
            let (done_tx, done_rx) = oneshot::channel();

            let server = tokio::spawn(async move {
                let (stream, _) = listener.accept().await.unwrap();
                let mut framed = Framed::new(stream, LinesCodec::new());
                assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:7:slow");
                let _ = seen_tx.send(());
                tokio::select! {
                    _ = done_rx => {}
                    second = framed.next() => {
                        if let Some(Ok(line)) = second {
                            assert_eq!(line, "REQ:8:new");
                            framed.send("RESP:8:ok".to_owned()).await.unwrap();
                        }
                    }
                }
            });

            let window = Duration::from_millis(60);
            let options = TcpClientOptions::default()
                .with_max_in_flight(1)
                .with_response_timeout(window)
                .with_late_response_grace(Duration::ZERO);
            let (session, _push_rx) =
                TcpClientSession::connect(addr, LinesCodec::new, LineCorrelator, options)
                    .await
                    .unwrap();

            let first = session.clone();
            let task = tokio::spawn(async move { first.submit("REQ:7:slow".to_owned()).await });
            seen_rx.await.unwrap();
            if abort {
                task.abort();
                assert!(task.await.is_err());
            } else {
                let outcome = task.await.unwrap().unwrap();
                assert!(matches!(outcome, TcpSubmitOutcome::Unknown(None)));
            }

            assert_eq!(session.in_flight(), 0, "abort={abort}");
            let second = session.submit("REQ:8:new".to_owned()).await.unwrap();
            assert!(
                matches!(second, TcpSubmitOutcome::Response(ref s) if s == "RESP:8:ok"),
                "abort={abort}, got {second:?}"
            );
            assert_eq!(session.in_flight(), 0);

            let _ = done_tx.send(());
            session.close().await;
            server.await.unwrap();
        }
    })
    .await
    .expect("test exceeded hard timeout");
}

#[tokio::test]
async fn tcp_external_cancel_absorbs_late_reply_during_grace_and_prevents_id_reuse_mismatch() {
    tokio::time::timeout(HARD_TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = oneshot::channel();
        let (send_late_tx, send_late_rx) = oneshot::channel();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut framed = Framed::new(stream, LinesCodec::new());
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:7:first");
            let _ = seen_tx.send(());
            send_late_rx.await.unwrap();
            // 发送已取消请求的迟到回包，再处理复用同一 ID 的新请求。
            framed.send("RESP:7:stale".to_owned()).await.unwrap();
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:7:reused");
            framed.send("RESP:7:fresh".to_owned()).await.unwrap();
        });

        let options = TcpClientOptions::default()
            .with_max_in_flight(1)
            .with_response_timeout(Duration::from_secs(2))
            .with_late_response_grace(Duration::from_millis(500));
        let (session, mut push_rx) =
            TcpClientSession::connect(addr, LinesCodec::new, LineCorrelator, options)
                .await
                .unwrap();

        let first = session.clone();
        let task = tokio::spawn(async move { first.submit("REQ:7:first".to_owned()).await });
        seen_rx.await.unwrap();
        task.abort();
        assert!(task.await.is_err());

        // 宽限期内窗口仍占位以隔离旧响应，收到迟到回包后立即吸收并释放窗口。
        assert_eq!(session.in_flight(), 1);
        send_late_tx.send(()).unwrap();

        let reused = session.submit("REQ:7:reused".to_owned()).await.unwrap();
        assert!(
            matches!(reused, TcpSubmitOutcome::Response(ref s) if s == "RESP:7:fresh"),
            "unexpected reply: {reused:?}"
        );
        assert_eq!(session.in_flight(), 0);
        assert!(
            push_rx.try_recv().is_err(),
            "stale late response must not leak into push_rx"
        );

        session.close().await;
        server.await.unwrap();
    })
    .await
    .expect("test exceeded hard timeout");
}

#[tokio::test]
async fn tcp_external_cancel_reclaims_window_after_grace_and_on_disconnect() {
    tokio::time::timeout(HARD_TIMEOUT, async {
        // 1) 宽限期满仍无回包：超时后自动释放窗口并允许复用 ID。
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = oneshot::channel();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut framed = Framed::new(stream, LinesCodec::new());
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:7:silent");
            let _ = seen_tx.send(());
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:7:after-grace");
            framed
                .send("RESP:7:after-grace-ok".to_owned())
                .await
                .unwrap();
        });

        let grace = Duration::from_millis(80);
        let options = TcpClientOptions::default()
            .with_max_in_flight(1)
            .with_response_timeout(Duration::from_secs(2))
            .with_late_response_grace(grace);
        let (session, _push_rx) =
            TcpClientSession::connect(addr, LinesCodec::new, LineCorrelator, options)
                .await
                .unwrap();

        let first = session.clone();
        let task = tokio::spawn(async move { first.submit("REQ:7:silent".to_owned()).await });
        seen_rx.await.unwrap();
        task.abort();
        assert!(task.await.is_err());
        assert_eq!(session.in_flight(), 1);

        let next = session
            .submit("REQ:7:after-grace".to_owned())
            .await
            .unwrap();
        assert!(matches!(
            next,
            TcpSubmitOutcome::Response(ref s) if s == "RESP:7:after-grace-ok"
        ));
        assert_eq!(session.in_flight(), 0);
        session.close().await;
        server.await.unwrap();

        // 2) 宽限期内对端断线：立即释放窗口，后续请求返回 NotSent。
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = oneshot::channel();
        let (drop_conn_tx, drop_conn_rx) = oneshot::channel();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut framed = Framed::new(stream, LinesCodec::new());
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:9:drop");
            let _ = seen_tx.send(());
            drop_conn_rx.await.unwrap();
            drop(framed);
        });

        let options = TcpClientOptions::default()
            .with_max_in_flight(1)
            .with_response_timeout(Duration::from_secs(2))
            .with_late_response_grace(Duration::from_secs(5));
        let (session, _push_rx) =
            TcpClientSession::connect(addr, LinesCodec::new, LineCorrelator, options)
                .await
                .unwrap();

        let first = session.clone();
        let task = tokio::spawn(async move { first.submit("REQ:9:drop".to_owned()).await });
        seen_rx.await.unwrap();
        task.abort();
        assert!(task.await.is_err());
        assert_eq!(session.in_flight(), 1);

        drop_conn_tx.send(()).unwrap();
        session.closed().await;
        assert_eq!(session.in_flight(), 0);
        assert!(matches!(
            session
                .submit("REQ:10:after-drop".to_owned())
                .await
                .unwrap(),
            TcpSubmitOutcome::NotSent
        ));
        server.await.unwrap();
    })
    .await
    .expect("test exceeded hard timeout");
}

#[tokio::test]
async fn tcp_cancel_while_waiting_for_window_does_not_send_or_leak() {
    tokio::time::timeout(HARD_TIMEOUT, async {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (seen_tx, seen_rx) = oneshot::channel();
        let (reply_first_tx, reply_first_rx) = oneshot::channel();

        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut framed = Framed::new(stream, LinesCodec::new());
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:1:hold");
            let _ = seen_tx.send(());
            reply_first_rx.await.unwrap();
            framed.send("RESP:1:ok".to_owned()).await.unwrap();
            assert_eq!(framed.next().await.unwrap().unwrap(), "REQ:3:third");
            framed.send("RESP:3:ok".to_owned()).await.unwrap();
        });

        let options = TcpClientOptions::default()
            .with_max_in_flight(1)
            .with_response_timeout(Duration::from_secs(2))
            .with_late_response_grace(Duration::ZERO);
        let (session, _push_rx) =
            TcpClientSession::connect(addr, LinesCodec::new, LineCorrelator, options)
                .await
                .unwrap();

        let s1 = session.clone();
        let first = tokio::spawn(async move { s1.submit("REQ:1:hold".to_owned()).await });
        seen_rx.await.unwrap();

        let s2 = session.clone();
        let blocked = tokio::spawn(async move { s2.submit("REQ:2:cancelled".to_owned()).await });
        tokio::task::yield_now().await;
        blocked.abort();
        assert!(blocked.await.is_err());

        reply_first_tx.send(()).unwrap();
        let r1 = first.await.unwrap().unwrap();
        assert!(matches!(r1, TcpSubmitOutcome::Response(ref s) if s == "RESP:1:ok"));
        assert_eq!(session.in_flight(), 0);

        let r3 = session.submit("REQ:3:third".to_owned()).await.unwrap();
        assert!(matches!(r3, TcpSubmitOutcome::Response(ref s) if s == "RESP:3:ok"));
        assert_eq!(session.in_flight(), 0);

        session.close().await;
        server.await.unwrap();
    })
    .await
    .expect("test exceeded hard timeout");
}
