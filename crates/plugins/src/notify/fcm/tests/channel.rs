use super::support::{fcm_config, recipient, setup_relay, FcmNotice, SEND_URL, TOKEN_URI};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use crate::notify::fcm::{FcmChannel, FcmError, FcmMessage};
use crate::notify::{ChannelDelivery, ChannelOutcome, NotifyChannel};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, CallFailure, FailureClass};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

#[tokio::test]
async fn fcm_concurrent_deliveries_share_single_flight_oauth_token() {
    let oauth_hits = Arc::new(AtomicUsize::new(0));
    let hits = oauth_hits.clone();
    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, move |req| {
            let count = hits.fetch_add(1, Ordering::SeqCst) + 1;
            let body = req.text();
            assert!(
                body.contains("grant_type=urn%3Aietf%3Aparams%3Aoauth%3Agrant-type%3Ajwt-bearer")
            );
            assert!(body.contains("assertion="));
            FakeResponse::json(&json!({
                "access_token": format!("tok-{count}"),
                "expires_in": 3600,
                "token_type": "Bearer"
            }))
        })
        .route(Method::POST, SEND_URL, |req| {
            assert_eq!(req.header("authorization"), Some("Bearer tok-1"));
            FakeResponse::json(&json!({ "name": "projects/demo-proj/messages/1" }))
        });

    let channel = FcmChannel::new(fcm_config()).unwrap();
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();

    let mut handles = Vec::new();
    for i in 0..8_u64 {
        let ch = channel.clone();
        let ctx = AppCtx::new(state.clone());
        let delivery = ChannelDelivery {
            outbox_id: i + 1,
            notification_id: format!("n-{i}"),
            name: "fcm_notice".to_owned(),
            recipient: recipient("42"),
            body: FcmMessage::new(format!("device-{i}"))
                .title("Hello")
                .to_value(),
            attempts: 1,
        };
        handles.push(tokio::spawn(async move {
            ch.deliver_outcome(&ctx, &delivery).await
        }));
    }
    for handle in handles {
        let outcome = handle.await.unwrap().unwrap();
        assert_eq!(outcome, ChannelOutcome::Delivered);
    }
    assert_eq!(oauth_hits.load(Ordering::SeqCst), 1);
    let fcm_requests = fake
        .sent()
        .into_iter()
        .filter(|req| req.url() == SEND_URL)
        .count();
    assert_eq!(fcm_requests, 8);
}

#[tokio::test]
async fn fcm_unauthorized_refreshes_token_and_retries_once() {
    let oauth_hits = Arc::new(AtomicUsize::new(0));
    let send_hits = Arc::new(AtomicUsize::new(0));
    let oauth_counter = oauth_hits.clone();
    let send_counter = send_hits.clone();
    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, move |_| {
            let n = oauth_counter.fetch_add(1, Ordering::SeqCst) + 1;
            FakeResponse::json(&json!({
                "access_token": format!("access-{n}"),
                "expires_in": 3600
            }))
        })
        .route(Method::POST, SEND_URL, move |req| {
            let n = send_counter.fetch_add(1, Ordering::SeqCst);
            if n == 0 {
                assert_eq!(req.header("authorization"), Some("Bearer access-1"));
                FakeResponse::status(401)
            } else {
                assert_eq!(req.header("authorization"), Some("Bearer access-2"));
                FakeResponse::json(&json!({ "name": "projects/demo-proj/messages/ok" }))
            }
        });

    let channel = FcmChannel::new(fcm_config()).unwrap();
    let (_, store, relay, state) = setup_relay(channel, &fake).await;
    store
        .notify(
            &recipient("42"),
            FcmNotice {
                message: FcmMessage::new("dev-1").title("Ping"),
            },
        )
        .await
        .unwrap();

    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.delivered, report.dead_lettered),
        (1, 1, 0)
    );
    assert_eq!(oauth_hits.load(Ordering::SeqCst), 2);
    assert_eq!(send_hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn fcm_persistent_unauthorized_fails_settled_without_looping() {
    let oauth_hits = Arc::new(AtomicUsize::new(0));
    let send_hits = Arc::new(AtomicUsize::new(0));
    let oauth_counter = oauth_hits.clone();
    let send_counter = send_hits.clone();
    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, move |_| {
            let n = oauth_counter.fetch_add(1, Ordering::SeqCst) + 1;
            FakeResponse::json(&json!({
                "access_token": format!("tok-{n}"),
                "expires_in": 3600
            }))
        })
        .route(Method::POST, SEND_URL, move |_| {
            send_counter.fetch_add(1, Ordering::SeqCst);
            FakeResponse::status(401)
        });

    let channel = FcmChannel::new(fcm_config()).unwrap();
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let err = channel
        .deliver_outcome(
            &AppCtx::new(state),
            &ChannelDelivery {
                outbox_id: 9,
                notification_id: "n9".to_owned(),
                name: "fcm_notice".to_owned(),
                recipient: recipient("42"),
                body: FcmMessage::new("t").to_value(),
                attempts: 1,
            },
        )
        .await
        .unwrap_err();
    assert!(matches!(err, FcmError::Denied { .. }));
    assert_eq!(err.code(), "notify_fcm_denied");
    assert_eq!(err.class(), FailureClass::Settled);
    assert_eq!(oauth_hits.load(Ordering::SeqCst), 2);
    assert_eq!(send_hits.load(Ordering::SeqCst), 2);
}
