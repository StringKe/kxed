use super::support::{SEND_URL, TEST_RSA_PEM, TOKEN_URI, fcm_config};
use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use crate::notify::ChannelOutcome;
use crate::notify::fcm::{
    FcmChannel, FcmConfig, FcmCredentialFuture, FcmCredentialResolver, FcmError, FcmMessage,
    FcmTarget,
};
use kxed_core::AppCtx;
use kxed_core::plugin::AppState;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

struct MapFcmResolver {
    configs: Arc<Mutex<HashMap<String, FcmConfig>>>,
    calls: Arc<AtomicUsize>,
}

impl FcmCredentialResolver for MapFcmResolver {
    fn resolve<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        credential_key: Option<&'a str>,
    ) -> FcmCredentialFuture<'a> {
        let configs = self.configs.clone();
        let calls = self.calls.clone();
        let key = credential_key.unwrap_or("default").to_owned();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            configs
                .lock()
                .unwrap()
                .get(&key)
                .cloned()
                .ok_or_else(|| FcmError::InvalidConfig(format!("missing fcm key: {key}")))
        })
    }
}

#[test]
fn fcm_message_preserves_legacy_token_json_and_supports_topic_condition_and_options() {
    let legacy: FcmMessage = serde_json::from_value(json!({
        "token": "legacy-tok",
        "title": "Hi",
        "body": "World"
    }))
    .unwrap();
    assert_eq!(legacy.target, FcmTarget::Token("legacy-tok".to_owned()));
    assert_eq!(legacy.token(), Some("legacy-tok"));
    assert!(!legacy.validate_only);
    let encoded = legacy.to_value();
    assert_eq!(encoded["token"], "legacy-tok");
    assert!(encoded.get("validate_only").is_none());

    let topic_msg = FcmMessage::to_topic("global-news")
        .image("https://7play.game/cover.png")
        .analytics_label("launch_v1")
        .validate_only(true);
    let topic_json = topic_msg.to_value();
    assert_eq!(topic_json["topic"], "global-news");
    assert_eq!(topic_json["validate_only"], true);
    let roundtrip: FcmMessage = serde_json::from_value(topic_json).unwrap();
    assert_eq!(roundtrip, topic_msg);

    let wire = topic_msg.to_wire_body().unwrap();
    assert_eq!(wire["validate_only"], true);
    assert_eq!(wire["message"]["topic"], "global-news");
    assert_eq!(
        wire["message"]["notification"]["image"],
        "https://7play.game/cover.png"
    );
    assert_eq!(
        wire["message"]["fcm_options"]["analytics_label"],
        "launch_v1"
    );

    let cond_msg = FcmMessage::to_condition("'vip' in topics && 'en' in topics").title("Promo");
    let cond_wire = cond_msg.to_wire_body().unwrap();
    assert_eq!(
        cond_wire["message"]["condition"],
        "'vip' in topics && 'en' in topics"
    );
    assert!(cond_wire.get("validate_only").is_none());

    assert!(
        serde_json::from_value::<FcmMessage>(json!({
            "token": "t",
            "topic": "news"
        }))
        .is_err()
    );
    assert!(serde_json::from_value::<FcmMessage>(json!({ "title": "no target" })).is_err());
    assert!(
        serde_json::from_value::<FcmMessage>(json!({
            "token": "t",
            "unexpected": 1
        }))
        .is_err()
    );

    assert!(matches!(
        FcmMessage::to_topic("/topics/news").to_wire_body(),
        Err(FcmError::InvalidRequest(_))
    ));
    assert!(matches!(
        FcmMessage::to_condition("   ").to_wire_body(),
        Err(FcmError::InvalidRequest(_))
    ));
}

#[tokio::test]
async fn fcm_send_delivers_topic_and_does_not_drop_topic_on_not_found() {
    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, |_| {
            FakeResponse::json(&json!({
                "access_token": "tok-sync",
                "expires_in": 3600
            }))
        })
        .route(Method::POST, SEND_URL, |req| {
            let body: Value = serde_json::from_slice(req.body()).unwrap();
            if body["message"]["topic"] == "missing" {
                FakeResponse::json(&json!({
                    "error": { "status": "NOT_FOUND", "message": "topic missing" }
                }))
                .with_status(404)
            } else {
                assert_eq!(body["validate_only"], true);
                assert_eq!(body["message"]["topic"], "announcements");
                assert_eq!(
                    body["message"]["notification"]["image"],
                    "https://cdn/img.png"
                );
                assert_eq!(
                    body["message"]["fcm_options"]["analytics_label"],
                    "campaign_a"
                );
                FakeResponse::json(&json!({ "name": "projects/demo-proj/messages/ok" }))
            }
        });

    let invalid_hits = Arc::new(AtomicUsize::new(0));
    let sink = invalid_hits.clone();
    let channel = FcmChannel::new(fcm_config())
        .unwrap()
        .on_invalid_token(move |_ctx, _tok| {
            let sink = sink.clone();
            async move {
                sink.fetch_add(1, Ordering::SeqCst);
            }
        });
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    let outcome = channel
        .send(
            &ctx,
            FcmMessage::to_topic("announcements")
                .title("Hello")
                .image("https://cdn/img.png")
                .analytics_label("campaign_a")
                .validate_only(true),
        )
        .await
        .unwrap();
    assert_eq!(outcome, ChannelOutcome::Delivered);

    let err = channel
        .send(&ctx, FcmMessage::to_topic("missing").title("Oops"))
        .await
        .unwrap_err();
    assert!(matches!(err, FcmError::Rejected { status: 404, .. }));
    assert_eq!(invalid_hits.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn fcm_dynamic_resolver_pools_token_caches_per_key_and_hot_rotates() {
    let token_uri_a = "https://oauth2.example.test/token-a";
    let token_uri_b = "https://oauth2.example.test/token-b";
    let send_url_a = "https://fcm.googleapis.com/v1/projects/proj-a/messages:send";
    let send_url_b = "https://fcm.googleapis.com/v1/projects/proj-b/messages:send";
    let send_url_a_rot = "https://fcm.googleapis.com/v1/projects/proj-a-v2/messages:send";

    let oauth_a_hits = Arc::new(AtomicUsize::new(0));
    let oauth_b_hits = Arc::new(AtomicUsize::new(0));
    let oa = oauth_a_hits.clone();
    let ob = oauth_b_hits.clone();

    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, |_| {
            FakeResponse::json(&json!({ "access_token": "tok-static", "expires_in": 3600 }))
        })
        .route(Method::POST, token_uri_a, move |_| {
            let n = oa.fetch_add(1, Ordering::SeqCst) + 1;
            FakeResponse::json(&json!({ "access_token": format!("tok-a-{n}"), "expires_in": 3600 }))
        })
        .route(Method::POST, token_uri_b, move |_| {
            let n = ob.fetch_add(1, Ordering::SeqCst) + 1;
            FakeResponse::json(&json!({ "access_token": format!("tok-b-{n}"), "expires_in": 3600 }))
        })
        .route(Method::POST, SEND_URL, |req| {
            assert_eq!(req.header("authorization"), Some("Bearer tok-static"));
            FakeResponse::json(&json!({ "name": "ok-static" }))
        })
        .route(Method::POST, send_url_a, |req| {
            assert_eq!(req.header("authorization"), Some("Bearer tok-a-1"));
            FakeResponse::json(&json!({ "name": "ok-a" }))
        })
        .route(Method::POST, send_url_b, |req| {
            assert_eq!(req.header("authorization"), Some("Bearer tok-b-1"));
            FakeResponse::json(&json!({ "name": "ok-b" }))
        })
        .route(Method::POST, send_url_a_rot, |req| {
            assert_eq!(req.header("authorization"), Some("Bearer tok-a-2"));
            FakeResponse::json(&json!({ "name": "ok-a-v2" }))
        });

    let cfg_a = FcmConfig::new("proj-a", "a@proj-a.iam.gserviceaccount.com", TEST_RSA_PEM)
        .with_token_uri(token_uri_a);
    let cfg_b = FcmConfig::new("proj-b", "b@proj-b.iam.gserviceaccount.com", TEST_RSA_PEM)
        .with_token_uri(token_uri_b);
    let cfg_a_v2 = FcmConfig::new(
        "proj-a-v2",
        "a@proj-a-v2.iam.gserviceaccount.com",
        TEST_RSA_PEM,
    )
    .with_token_uri(token_uri_a);

    let configs = Arc::new(Mutex::new(HashMap::from([
        ("app-a".to_owned(), cfg_a),
        ("app-b".to_owned(), cfg_b),
    ])));
    let resolver_calls = Arc::new(AtomicUsize::new(0));
    let channel = FcmChannel::new(fcm_config())
        .unwrap()
        .with_credential_resolver(MapFcmResolver {
            configs: configs.clone(),
            calls: resolver_calls.clone(),
        });

    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    assert_eq!(
        channel
            .send(&ctx, FcmMessage::new("dev-static").title("S"))
            .await
            .unwrap(),
        ChannelOutcome::Delivered
    );
    assert_eq!(resolver_calls.load(Ordering::SeqCst), 0);

    for _ in 0..2 {
        assert_eq!(
            channel
                .send(&ctx, FcmMessage::new("dev-a").credential_key("app-a"))
                .await
                .unwrap(),
            ChannelOutcome::Delivered
        );
    }
    assert_eq!(oauth_a_hits.load(Ordering::SeqCst), 1);

    assert_eq!(
        channel
            .send(&ctx, FcmMessage::new("dev-b").credential_key("app-b"))
            .await
            .unwrap(),
        ChannelOutcome::Delivered
    );
    assert_eq!(oauth_b_hits.load(Ordering::SeqCst), 1);

    configs.lock().unwrap().insert("app-a".to_owned(), cfg_a_v2);
    assert_eq!(
        channel
            .send(&ctx, FcmMessage::new("dev-a-rot").credential_key("app-a"))
            .await
            .unwrap(),
        ChannelOutcome::Delivered
    );
    assert_eq!(oauth_a_hits.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn fcm_invalid_token_with_delivery_receives_recipient_and_notification_id() {
    use super::support::recipient;
    use crate::notify::{ChannelDelivery, NotifyChannel};

    let fake = HttpFake::new()
        .route(Method::POST, TOKEN_URI, |_| {
            FakeResponse::json(&json!({ "access_token": "tok-1", "expires_in": 3600 }))
        })
        .route(Method::POST, SEND_URL, |_| {
            FakeResponse::json(&json!({
                "error": {
                    "status": "NOT_FOUND",
                    "message": "unregistered",
                    "details": [{ "errorCode": "UNREGISTERED" }]
                }
            }))
            .with_status(404)
        });

    let captured = Arc::new(Mutex::new(Vec::new()));
    let sink = captured.clone();
    let legacy_hits = Arc::new(AtomicUsize::new(0));
    let legacy_sink = legacy_hits.clone();

    let channel = FcmChannel::new(fcm_config())
        .unwrap()
        .on_invalid_token(move |_ctx, _token| {
            let legacy_sink = legacy_sink.clone();
            async move {
                legacy_sink.fetch_add(1, Ordering::SeqCst);
            }
        })
        .on_invalid_token_with_delivery(move |_ctx, token, delivery| {
            let sink = sink.clone();
            async move {
                sink.lock()
                    .unwrap()
                    .push((token, delivery.notification_id, delivery.recipient));
            }
        });

    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);
    let to = recipient("99");
    let delivery = ChannelDelivery {
        outbox_id: 55,
        notification_id: "notif-55".to_owned(),
        name: "fcm_notice".to_owned(),
        recipient: to.clone(),
        body: FcmMessage::new("dead-tok-55").title("Hi").to_value(),
        attempts: 1,
    };

    let outcome = channel.deliver_outcome(&ctx, &delivery).await.unwrap();
    assert!(matches!(outcome, ChannelOutcome::Dropped { .. }));
    assert_eq!(legacy_hits.load(Ordering::SeqCst), 1);
    let items = captured.lock().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, "dead-tok-55");
    assert_eq!(items[0].1, "notif-55");
    assert_eq!(items[0].2, to);
}

#[tokio::test]
async fn invalidation_uses_the_same_key_as_resolution() {
    let ctx = AppCtx::new(AppState::default());
    let configs = ["one", "two"].map(|key| (key.to_owned(), fcm_config()));
    let channel = FcmChannel::from_resolver(MapFcmResolver {
        configs: Arc::new(Mutex::new(HashMap::from(configs))),
        calls: Arc::new(AtomicUsize::new(0)),
    });
    let resolve = |key| channel.credentials.resolve(&ctx, Some(key));
    let other = resolve("two").await.unwrap();
    for key in ["one", " one ", "\tone\n", "\u{3000}one"] {
        let cached = resolve(key).await.unwrap();
        assert!(Arc::ptr_eq(&cached, &resolve("one").await.unwrap()));
        channel.invalidate_credential(key);
        assert!(!Arc::ptr_eq(&cached, &resolve("one").await.unwrap()));
        assert!(Arc::ptr_eq(&other, &resolve("two").await.unwrap()));
    }
    channel.clear_credential_cache();
    assert!(!Arc::ptr_eq(&other, &resolve("two").await.unwrap()));
}
