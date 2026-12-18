use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use crate::notify::webpush::crypto::derive_content_keys;
use crate::notify::webpush::{
    DeclarativeWebPushNotification, WebPushChannel, WebPushConfig, WebPushCredentialFuture,
    WebPushCredentialResolver, WebPushError, WebPushMessage, WebPushNotification,
    WebPushNotificationAction, WebPushSubscription, DECLARATIVE_WEBPUSH_CONTENT_TYPE,
    DECLARATIVE_WEBPUSH_VERSION, DEFAULT_WEBPUSH_CONTENT_TYPE,
};
use crate::notify::ChannelOutcome;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kxed_core::plugin::AppState;
use kxed_core::AppCtx;
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{EcdsaKeyPair, ECDSA_P256_SHA256_FIXED_SIGNING};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn generate_config(subject: &str) -> WebPushConfig {
    let rng = SystemRandom::new();
    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let raw_private = URL_SAFE_NO_PAD.encode(&doc.as_ref()[36..68]);
    WebPushConfig::new(subject, raw_private)
}

fn generate_subscription(
    endpoint: &str,
) -> (EphemeralPrivateKey, [u8; 65], [u8; 16], WebPushSubscription) {
    let rng = SystemRandom::new();
    let private = EphemeralPrivateKey::generate(&ECDH_P256, &rng).unwrap();
    let public: [u8; 65] = private
        .compute_public_key()
        .unwrap()
        .as_ref()
        .try_into()
        .unwrap();
    let mut auth = [0u8; 16];
    rng.fill(&mut auth).unwrap();
    let sub = WebPushSubscription::new(
        endpoint,
        URL_SAFE_NO_PAD.encode(public),
        URL_SAFE_NO_PAD.encode(auth),
    );
    (private, public, auth, sub)
}

fn decrypt_payload(
    ua_private: EphemeralPrivateKey,
    ua_public: &[u8; 65],
    auth: &[u8; 16],
    body: &[u8],
) -> Value {
    let salt: [u8; 16] = body[0..16].try_into().unwrap();
    let as_public: [u8; 65] = body[21..86].try_into().unwrap();
    let peer = UnparsedPublicKey::new(&ECDH_P256, as_public.as_slice());
    let shared = agree_ephemeral(ua_private, &peer, |s| Ok::<_, ()>(s.to_vec()))
        .unwrap()
        .unwrap();
    let keys = derive_content_keys(ua_public, auth, &as_public, &shared, &salt).unwrap();
    let mut encrypted = body[86..].to_vec();
    let plain = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &*keys.cek).unwrap())
        .open_in_place(
            Nonce::assume_unique_for_key(*keys.nonce),
            Aad::empty(),
            &mut encrypted,
        )
        .unwrap();
    assert_eq!(*plain.last().unwrap(), 0x02);
    serde_json::from_slice(&plain[..plain.len() - 1]).unwrap()
}

fn extract_vapid_pub(auth_header: &str) -> String {
    let rest = auth_header.strip_prefix("vapid t=").unwrap();
    let (_, key_b64) = rest.split_once(", k=").unwrap();
    key_b64.to_owned()
}

struct MapResolver {
    configs: Arc<Mutex<HashMap<String, WebPushConfig>>>,
    calls: Arc<AtomicUsize>,
}

impl WebPushCredentialResolver for MapResolver {
    fn resolve<'a>(
        &'a self,
        _ctx: &'a AppCtx,
        credential_key: Option<&'a str>,
    ) -> WebPushCredentialFuture<'a> {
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
                .ok_or_else(|| WebPushError::InvalidConfig(format!("missing key: {key}")))
        })
    }
}

#[tokio::test]
async fn declarative_web_push_sets_notification_json_content_type_and_8030_envelope() {
    let endpoint = "https://web.push.apple.com/Q-declarative-test";
    let (ua_private, ua_public, auth, sub) = generate_subscription(endpoint);
    let channel = WebPushChannel::new(generate_config("mailto:push@example.com")).unwrap();
    let fake = HttpFake::new().route(Method::POST, endpoint, |_| FakeResponse::status(201));
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    let declarative =
        DeclarativeWebPushNotification::new("Daily Bonus", "https://7play.game/bonus")
            .body("Claim your daily coins")
            .icon("https://7play.game/icon.png")
            .badge("https://7play.game/badge.png")
            .image("https://7play.game/hero.png")
            .tag("bonus-1")
            .renotify(true)
            .silent(false)
            .action(
                WebPushNotificationAction::new("claim", "Claim Now")
                    .navigate("https://7play.game/bonus?claim=1")
                    .icon("https://7play.game/action.png"),
            )
            .data(json!({ "campaign": "daily" }))
            .app_badge(3);

    let msg = WebPushMessage::new(sub).declarative(declarative);
    let outcome = channel.send(&ctx, msg).await.unwrap();
    assert_eq!(outcome, ChannelOutcome::Delivered);

    let sent = fake.sent();
    assert_eq!(sent.len(), 1);
    let req = &sent[0];
    assert_eq!(
        req.header("content-type"),
        Some(DECLARATIVE_WEBPUSH_CONTENT_TYPE)
    );
    assert_eq!(req.header("content-encoding"), Some("aes128gcm"));

    let decoded = decrypt_payload(ua_private, &ua_public, &auth, req.body());
    assert_eq!(
        decoded,
        json!({
            "web_push": DECLARATIVE_WEBPUSH_VERSION,
            "notification": {
                "title": "Daily Bonus",
                "navigate": "https://7play.game/bonus",
                "body": "Claim your daily coins",
                "icon": "https://7play.game/icon.png",
                "badge": "https://7play.game/badge.png",
                "image": "https://7play.game/hero.png",
                "tag": "bonus-1",
                "renotify": true,
                "silent": false,
                "actions": [
                    {
                        "action": "claim",
                        "title": "Claim Now",
                        "navigate": "https://7play.game/bonus?claim=1",
                        "icon": "https://7play.game/action.png"
                    }
                ],
                "data": { "campaign": "daily" },
                "app_badge": 3
            }
        })
    );
}

#[tokio::test]
async fn sw_notification_builder_uses_default_octet_stream_and_converts_to_declarative() {
    let endpoint = "https://updates.push.services.mozilla.com/wpush/v2/sw-test";
    let (ua_private, ua_public, auth, sub) = generate_subscription(endpoint);
    let channel = WebPushChannel::new(generate_config("mailto:push@example.com")).unwrap();
    let fake = HttpFake::new().route(Method::POST, endpoint, |_| FakeResponse::status(201));
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    let sw_notif = WebPushNotification::new("Match Ready")
        .body("Join room #7")
        .icon("/icon.png")
        .tag("match-7")
        .data(json!({ "room": 7 }))
        .app_badge(1);
    let msg = WebPushMessage::notification(sub, &sw_notif);
    let outcome = channel.send(&ctx, msg).await.unwrap();
    assert_eq!(outcome, ChannelOutcome::Delivered);

    let sent = fake.sent();
    assert_eq!(
        sent[0].header("content-type"),
        Some(DEFAULT_WEBPUSH_CONTENT_TYPE)
    );
    let decoded = decrypt_payload(ua_private, &ua_public, &auth, sent[0].body());
    assert_eq!(decoded["title"], "Match Ready");
    assert_eq!(decoded["body"], "Join room #7");
    assert_eq!(decoded["app_badge"], 1);

    let decl = sw_notif.into_declarative("https://7play.game/room/7");
    let envelope = decl.to_value();
    assert_eq!(envelope["web_push"], 8030);
    assert_eq!(
        envelope["notification"]["navigate"],
        "https://7play.game/room/7"
    );
    assert_eq!(envelope["notification"]["title"], "Match Ready");
}

#[tokio::test]
async fn webpush_rejects_invalid_content_type_and_missing_resolver() {
    let endpoint = "https://fcm.googleapis.com/fcm/send/bad-ct";
    let (_, _, _, sub) = generate_subscription(endpoint);
    let channel = WebPushChannel::new(generate_config("mailto:push@example.com")).unwrap();
    let fake = HttpFake::new().allow_stray();
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    let err = channel
        .send(
            &ctx,
            WebPushMessage::text(sub.clone(), "hi").content_type("text/plain\r\nx-injected: 1"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, WebPushError::InvalidRequest(_)));

    let err = channel
        .send(
            &ctx,
            WebPushMessage::text(sub, "hi").credential_key("tenant-a"),
        )
        .await
        .unwrap_err();
    assert!(matches!(err, WebPushError::InvalidConfig(_)));
    fake.assert_nothing_sent();
}

#[tokio::test]
async fn webpush_dynamic_resolver_routes_by_key_and_hot_rotates_vapid_keys() {
    let endpoint = "https://fcm.googleapis.com/fcm/send/dynamic-key";
    let (_, _, _, sub) = generate_subscription(endpoint);
    let static_cfg = generate_config("mailto:default@example.com");
    let static_pub = static_cfg.vapid_public_key_base64url().unwrap();

    let cfg_a_v1 = generate_config("mailto:a1@example.com");
    let pub_a_v1 = cfg_a_v1.vapid_public_key_base64url().unwrap();
    let cfg_a_v2 = generate_config("mailto:a2@example.com");
    let pub_a_v2 = cfg_a_v2.vapid_public_key_base64url().unwrap();

    let configs = Arc::new(Mutex::new(HashMap::from([(
        "brand-a".to_owned(),
        cfg_a_v1,
    )])));
    let calls = Arc::new(AtomicUsize::new(0));
    let resolver = MapResolver {
        configs: configs.clone(),
        calls: calls.clone(),
    };

    let channel = WebPushChannel::new(static_cfg)
        .unwrap()
        .with_credential_resolver(resolver);
    let fake = HttpFake::new().route(Method::POST, endpoint, |_| FakeResponse::status(201));
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    channel
        .send(&ctx, WebPushMessage::text(sub.clone(), "static"))
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    channel
        .send(
            &ctx,
            WebPushMessage::text(sub.clone(), "dyn-v1").credential_key("brand-a"),
        )
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    configs
        .lock()
        .unwrap()
        .insert("brand-a".to_owned(), cfg_a_v2);
    channel
        .send(
            &ctx,
            WebPushMessage::text(sub.clone(), "dyn-v2").credential_key("brand-a"),
        )
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);

    let sent = fake.sent();
    assert_eq!(sent.len(), 3);
    assert_eq!(
        extract_vapid_pub(sent[0].header("authorization").unwrap()),
        static_pub
    );
    assert_eq!(
        extract_vapid_pub(sent[1].header("authorization").unwrap()),
        pub_a_v1
    );
    assert_eq!(
        extract_vapid_pub(sent[2].header("authorization").unwrap()),
        pub_a_v2
    );

    let pure_dynamic = WebPushChannel::from_resolver(MapResolver {
        configs: Arc::new(Mutex::new(HashMap::from([(
            "default".to_owned(),
            generate_config("mailto:pure@example.com"),
        )]))),
        calls: Arc::new(AtomicUsize::new(0)),
    });
    assert_eq!(pure_dynamic.default_vapid_public_key(), None);
    assert_eq!(pure_dynamic.vapid_public_key(), "");
    assert_eq!(
        pure_dynamic
            .send(&ctx, WebPushMessage::text(sub, "pure"))
            .await
            .unwrap(),
        ChannelOutcome::Delivered
    );
}

#[tokio::test]
async fn webpush_invalid_subscription_with_delivery_receives_recipient_and_notification_id() {
    use crate::notify::{ChannelDelivery, NotifyChannel, Recipient};
    use kxed_core::GuardName;

    let endpoint = "https://fcm.googleapis.com/fcm/send/gone-with-delivery";
    let (_, _, _, sub) = generate_subscription(endpoint);
    let captured = Arc::new(Mutex::new(Vec::new()));
    let sink = captured.clone();
    let legacy_hits = Arc::new(AtomicUsize::new(0));
    let legacy_sink = legacy_hits.clone();

    let channel = WebPushChannel::new(generate_config("mailto:push@example.com"))
        .unwrap()
        .on_invalid_subscription(move |_ctx, _sub| {
            let legacy_sink = legacy_sink.clone();
            async move {
                legacy_sink.fetch_add(1, Ordering::SeqCst);
            }
        })
        .on_invalid_subscription_with_delivery(move |_ctx, expired, delivery| {
            let sink = sink.clone();
            async move {
                sink.lock().unwrap().push((
                    expired.endpoint,
                    delivery.notification_id,
                    delivery.recipient,
                ));
            }
        });

    let fake = HttpFake::new().route(Method::POST, endpoint, |_| FakeResponse::status(410));
    let state = AppState::default();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);
    let to = Recipient::user_of(GuardName::new("user").unwrap(), "88");
    let delivery = ChannelDelivery {
        outbox_id: 77,
        notification_id: "notif-77".to_owned(),
        name: "alert".to_owned(),
        recipient: to.clone(),
        body: WebPushMessage::text(sub, "hi").to_value(),
        attempts: 1,
    };

    let outcome = channel.deliver_outcome(&ctx, &delivery).await.unwrap();
    assert!(matches!(outcome, ChannelOutcome::Dropped { .. }));
    assert_eq!(legacy_hits.load(Ordering::SeqCst), 1);
    let items = captured.lock().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, endpoint);
    assert_eq!(items[0].1, "notif-77");
    assert_eq!(items[0].2, to);
}

#[tokio::test]
async fn invalidation_uses_the_same_key_as_resolution() {
    let ctx = AppCtx::new(AppState::default());
    let configs =
        ["one", "two"].map(|key| (key.to_owned(), generate_config("mailto:pool@example.com")));
    let channel = WebPushChannel::from_resolver(MapResolver {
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

#[test]
fn declarative_conversion_preserves_options_and_replaces_navigation() {
    for count in 0..=4 {
        for quiet in [false, true] {
            let buttons = (0..count)
                .map(|i| {
                    WebPushNotificationAction::new(i.to_string(), "详情")
                        .navigate("/item")
                        .icon("i")
                })
                .collect();
            let notification = WebPushNotification::new("订单")
                .navigate("/old")
                .action(WebPushNotificationAction::new("old", "旧入口"))
                .actions(buttons)
                .silent(quiet)
                .renotify(!quiet)
                .app_badge(count)
                .data(json!({"status":"paid"}));
            let mut expected = notification.to_value();
            assert_eq!(expected["navigate"], "/old");
            assert_eq!(expected["silent"], quiet);
            assert_eq!(expected["renotify"], !quiet);
            assert_eq!(expected.get("actions").is_none(), count == 0);
            for i in 0..count {
                assert_eq!(
                    expected["actions"][i as usize],
                    json!({"action":i.to_string(),"title":"详情","navigate":"/item","icon":"i"})
                );
            }
            expected["navigate"] = json!("/new");
            assert_eq!(
                notification.into_declarative("/new").to_value(),
                json!({"web_push":8030,"notification":expected}),
            );
        }
    }
}
