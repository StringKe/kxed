use super::support::{fcm_config, recipient, setup_relay, FcmNotice, SEND_URL, TOKEN_URI};
use crate::http_client::{FakeResponse, HttpFake, Method};
use crate::notify::fcm::{FcmChannel, FcmMessage};
use crate::notify::store::sql::now_ms;
use crate::notify::store::OUTBOX_TABLE;
use crate::seaorm::sea_orm::{ConnectionTrait, Statement};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[tokio::test]
async fn fcm_unregistered_invokes_callback_and_drops_without_dead_letter() {
    let invalidated = Arc::new(Mutex::new(Vec::new()));
    let sink = invalidated.clone();
    let channel = FcmChannel::new(fcm_config())
        .unwrap()
        .on_invalid_token(move |_ctx, token| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push(token);
            }
        });
    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, |_| {
            FakeResponse::json(&json!({ "access_token": "tok-1", "expires_in": 3600 }))
        })
        .route(Method::POST, SEND_URL, |_| {
            FakeResponse::json(&json!({
                "error": {
                    "code": 404,
                    "message": "Requested entity was not found.",
                    "status": "NOT_FOUND",
                    "details": [{
                        "@type": "type.googleapis.com/google.firebase.fcm.v1.FcmError",
                        "errorCode": "UNREGISTERED"
                    }]
                }
            }))
            .with_status(404)
        });

    let (db, store, relay, state) = setup_relay(channel, &fake).await;
    store
        .notify(
            &recipient("42"),
            FcmNotice {
                message: FcmMessage::new("dead-device-token").body("bye"),
            },
        )
        .await
        .unwrap();

    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.dropped, report.dead_lettered),
        (1, 1, 0)
    );
    assert_eq!(
        invalidated.lock().unwrap().as_slice(),
        &["dead-device-token".to_owned()]
    );
    assert!(store.dead_letters(None, None, 10).await.unwrap().is_empty());
    let rows = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT id FROM {OUTBOX_TABLE}"),
        ))
        .await
        .unwrap();
    assert!(rows.is_empty());
}

#[tokio::test]
async fn fcm_rate_limit_honors_retry_after_and_invalid_argument_dead_letters() {
    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, |_| {
            FakeResponse::json(&json!({ "access_token": "tok-1", "expires_in": 3600 }))
        })
        .route(Method::POST, SEND_URL, |req| {
            let body: Value = req.json().unwrap();
            let token = body["message"]["token"].as_str().unwrap();
            if token == "quota-token" {
                FakeResponse::json(&json!({
                    "error": {
                        "code": 429,
                        "message": "Quota exceeded",
                        "status": "RESOURCE_EXHAUSTED",
                        "details": [{ "errorCode": "QUOTA_EXCEEDED" }]
                    }
                }))
                .with_status(429)
                .header("retry-after", "90")
            } else {
                FakeResponse::json(&json!({
                    "error": {
                        "code": 400,
                        "message": "Invalid argument",
                        "status": "INVALID_ARGUMENT",
                        "details": [{ "errorCode": "INVALID_ARGUMENT" }]
                    }
                }))
                .with_status(400)
            }
        });

    let channel = FcmChannel::new(fcm_config()).unwrap();
    let (db, store, relay, state) = setup_relay(channel, &fake).await;
    store
        .notify(
            &recipient("1"),
            FcmNotice {
                message: FcmMessage::new("quota-token").title("Quota"),
            },
        )
        .await
        .unwrap();
    store
        .notify(
            &recipient("2"),
            FcmNotice {
                message: FcmMessage::new("bad-token").title("Bad"),
            },
        )
        .await
        .unwrap();

    let before = now_ms();
    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.retried, report.dead_lettered),
        (2, 1, 1)
    );

    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT lease_until, attempts FROM {OUTBOX_TABLE}"),
        ))
        .await
        .unwrap()
        .unwrap();
    let wait_ms = row.try_get_by_index::<i64>(0).unwrap() - before;
    assert_eq!(row.try_get_by_index::<i32>(1).unwrap(), 1);
    assert!(
        (89_000..=95_000).contains(&wait_ms),
        "expected ~90s Retry-After, got {wait_ms}ms"
    );

    let letters = store.dead_letters(Some("fcm"), None, 10).await.unwrap();
    assert_eq!(letters.len(), 1);
    assert!(
        letters[0].reason.starts_with("notify_fcm_rejected: "),
        "{}",
        letters[0].reason
    );
}
