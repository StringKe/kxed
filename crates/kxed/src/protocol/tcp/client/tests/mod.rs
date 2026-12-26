mod cancel;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use tokio::net::TcpListener;
use tokio::sync::Notify;
use tokio_util::codec::{Framed, LinesCodec};

use super::*;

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

#[tokio::test]
async fn tcp_client_session_multiplexes_out_of_order_replies_and_unsolicited_pushes() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut framed = Framed::new(stream, LinesCodec::new());
        let first = framed.next().await.unwrap().unwrap();
        let second = framed.next().await.unwrap().unwrap();
        assert_eq!(first, "REQ:1:alpha");
        assert_eq!(second, "REQ:2:beta");

        framed.send("PUSH:hello".to_owned()).await.unwrap();
        framed.send("RESP:2:ok-beta".to_owned()).await.unwrap();
        framed.send("RESP:1:ok-alpha".to_owned()).await.unwrap();
        tokio::time::sleep(Duration::from_millis(50)).await;
    });

    let (session, mut push_rx) = TcpClientSession::connect(
        addr,
        LinesCodec::new,
        LineCorrelator,
        TcpClientOptions::default().with_max_in_flight(2),
    )
    .await
    .unwrap();

    let s1 = session.clone();
    let s2 = session.clone();
    let t1 = tokio::spawn(async move { s1.submit("REQ:1:alpha".to_owned()).await.unwrap() });
    let t2 = tokio::spawn(async move { s2.submit("REQ:2:beta".to_owned()).await.unwrap() });

    let (r1, r2) = tokio::join!(t1, t2);
    assert!(matches!(r1.unwrap(), TcpSubmitOutcome::Response(ref s) if s == "RESP:1:ok-alpha"));
    assert!(matches!(r2.unwrap(), TcpSubmitOutcome::Response(ref s) if s == "RESP:2:ok-beta"));
    assert_eq!(push_rx.recv().await.as_deref(), Some("PUSH:hello"));
    assert_eq!(session.in_flight(), 0);

    session.close().await;
    server.await.unwrap();
}

#[tokio::test]
async fn tcp_client_session_preserves_late_response_within_grace_and_distinguishes_not_sent() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server = tokio::spawn(async move {
        let (stream, _) = listener.accept().await.unwrap();
        let mut framed = Framed::new(stream, LinesCodec::new());
        let first = framed.next().await.unwrap().unwrap();
        assert_eq!(first, "REQ:7:slow");
        tokio::time::sleep(Duration::from_millis(90)).await;
        framed.send("RESP:7:late-ok".to_owned()).await.unwrap();

        let second = framed.next().await.unwrap().unwrap();
        assert_eq!(second, "REQ:8:drop");
        drop(framed);
    });

    let options = TcpClientOptions::default()
        .with_response_timeout(Duration::from_millis(35))
        .with_late_response_grace(Duration::from_millis(250));
    let (session, _push_rx) =
        TcpClientSession::connect(addr, LinesCodec::new, LineCorrelator, options)
            .await
            .unwrap();

    let outcome = session.submit("REQ:7:slow".to_owned()).await.unwrap();
    let late = match outcome {
        TcpSubmitOutcome::Unknown(Some(late)) => late,
        other => panic!("expected Unknown(Some(late)), got {other:?}"),
    };
    assert_eq!(late.wait().await.as_deref(), Some("RESP:7:late-ok"));
    assert_eq!(session.in_flight(), 0);

    let outcome_after_drop = session.submit("REQ:8:drop".to_owned()).await.unwrap();
    assert!(matches!(
        outcome_after_drop,
        TcpSubmitOutcome::Unknown(None)
    ));

    session.closed().await;
    let outcome_closed = session
        .submit("REQ:9:after-close".to_owned())
        .await
        .unwrap();
    assert!(matches!(outcome_closed, TcpSubmitOutcome::NotSent));

    server.await.unwrap();
}

#[tokio::test]
async fn tcp_client_reconnects_runs_hooks_and_sends_graceful_logout() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let logout_seen = Arc::new(Notify::new());
    let logout_seen_server = Arc::clone(&logout_seen);

    let server = tokio::spawn(async move {
        let (stream1, _) = listener.accept().await.unwrap();
        let mut framed1 = Framed::new(stream1, LinesCodec::new());
        assert_eq!(framed1.next().await.unwrap().unwrap(), "REQ:100:hello");
        framed1.send("RESP:100:bound".to_owned()).await.unwrap();
        drop(framed1);

        let (stream2, _) = listener.accept().await.unwrap();
        let mut framed2 = Framed::new(stream2, LinesCodec::new());
        assert_eq!(framed2.next().await.unwrap().unwrap(), "REQ:101:hello");
        framed2.send("RESP:101:bound".to_owned()).await.unwrap();
        assert_eq!(framed2.next().await.unwrap().unwrap(), "REQ:102:ping");
        framed2.send("RESP:102:pong".to_owned()).await.unwrap();
        assert_eq!(framed2.next().await.unwrap().unwrap(), "LOGOUT");
        logout_seen_server.notify_one();
    });

    let connects = Arc::new(AtomicUsize::new(0));
    let connects_hook = Arc::clone(&connects);
    let options = TcpClientOptions::default()
        .with_reconnect_policy(
            TcpReconnectPolicy::default()
                .with_initial_delay(Duration::from_millis(20))
                .with_max_delay(Duration::from_millis(40))
                .with_jitter_percent(0),
        )
        .with_logout_timeout(Duration::from_millis(300));

    let (client, _push_rx) = TcpClient::spawn_with_hooks(
        addr,
        LinesCodec::new,
        LineCorrelator,
        options,
        Some(Arc::new(move |session| {
            let id = 100 + connects_hook.fetch_add(1, Ordering::SeqCst) as u64;
            Box::pin(async move {
                match session.submit(format!("REQ:{id}:hello")).await {
                    Ok(TcpSubmitOutcome::Response(resp)) if resp.ends_with(":bound") => Ok(()),
                    other => Err(format!("unexpected handshake outcome: {other:?}")),
                }
            })
        })),
        Some(Arc::new(|writer| {
            Box::pin(async move {
                let _ = writer.send("LOGOUT".to_owned()).await;
            })
        })),
    );

    let deadline = tokio::time::Instant::now() + kxed_core::testing::EVENT_LIMIT;
    loop {
        if connects.load(Ordering::SeqCst) >= 2 && client.is_connected() {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "client did not reconnect in time"
        );
        tokio::time::sleep(Duration::from_millis(15)).await;
    }

    let reply = client.submit("REQ:102:ping".to_owned()).await.unwrap();
    assert!(matches!(reply, TcpSubmitOutcome::Response(ref s) if s == "RESP:102:pong"));

    client.close().await;
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, logout_seen.notified())
        .await
        .expect("server did not observe graceful logout");
    server.await.unwrap();
}
