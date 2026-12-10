use crate::http_client::{FakeResponse, HttpClient, HttpFake, Method};
use crate::notify::channel::ChannelRegistry;
use crate::notify::relay::NotifyRelay;
use crate::notify::store::schema::create_statements;
use crate::notify::store::sql::now_ms;
use crate::notify::store::{NotifyStore, OUTBOX_TABLE};
use crate::notify::webpush::crypto::derive_content_keys;
use crate::notify::webpush::{
    WebPushChannel, WebPushConfig, WebPushError, WebPushMessage, WebPushSubscription,
    WebPushUrgency,
};
use crate::notify::{
    ChannelDelivery, Channels, Notification, NotifyChannel, NotifyConfig, Recipient,
};
use crate::seaorm::sea_orm::{
    ConnectOptions, ConnectionTrait, Database, DatabaseConnection, Statement,
};
use crate::seaorm::SqlDialect;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
use kxed_core::{AppCtx, CallFailure, FailureClass, GuardName, Uid};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, AES_128_GCM};
use ring::agreement::{agree_ephemeral, EphemeralPrivateKey, UnparsedPublicKey, ECDH_P256};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{
    EcdsaKeyPair, UnparsedPublicKey as VerifyPublicKey, ECDSA_P256_SHA256_FIXED,
    ECDSA_P256_SHA256_FIXED_SIGNING,
};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

struct NoopPush;

impl UserPush for NoopPush {
    fn push(&self, _state: &AppState, _uid: Uid, _notice: UserNotice) -> UserPushFuture {
        Box::pin(std::future::ready(Ok(true)))
    }

    fn refresh_inbox(&self, _state: &AppState, _uid: Uid, _id: &str) -> InboxRefreshFuture {
        Box::pin(std::future::ready(()))
    }
}

struct PushNotice {
    message: WebPushMessage,
}

impl Notification for PushNotice {
    const NAME: &'static str = "webpush_notice";

    fn via(&self, _to: &Recipient) -> Channels {
        Channels::new().custom("webpush")
    }

    fn to_database(&self) -> Value {
        json!({})
    }

    fn to_channel(&self, _channel: &str) -> Value {
        self.message.to_value()
    }
}

fn generate_config() -> WebPushConfig {
    let rng = SystemRandom::new();
    let doc = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng).unwrap();
    let raw_private = URL_SAFE_NO_PAD.encode(&doc.as_ref()[36..68]);
    WebPushConfig::new("mailto:push@example.com", raw_private)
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

async fn setup_relay(
    channel: WebPushChannel,
    fake: &HttpFake,
) -> (
    Arc<DatabaseConnection>,
    Arc<NotifyStore>,
    NotifyRelay,
    AppState,
) {
    let mut options = ConnectOptions::new("sqlite::memory:");
    options.max_connections(1).min_connections(1);
    let db = Arc::new(Database::connect(options).await.unwrap());
    for sql in create_statements(
        SqlDialect::Sqlite,
        &crate::notify::store::NotifyTables::default(),
    ) {
        db.execute_unprepared(&sql).await.unwrap();
    }
    let mut registry = ChannelRegistry::default();
    registry.register("webpush".to_owned(), channel);
    let store = Arc::new(NotifyStore::new(db.clone()).with_channels(Arc::new(registry)));
    let relay = NotifyRelay::new(
        store.clone(),
        Arc::new(InstalledUserPush::new(Arc::new(NoopPush))),
        Arc::new(NotifyConfig::default()),
    );
    let state = AppState::default();
    state.insert("test", HttpClient::fake(fake)).unwrap();
    (db, store, relay, state)
}

fn recipient() -> Recipient {
    Recipient::user_of(GuardName::new("user").unwrap(), "42")
}

#[tokio::test]
async fn webpush_channel_delivers_encrypted_payload_and_valid_vapid_header() {
    let endpoint = "https://updates.push.services.mozilla.com/wpush/v2/sub-token-1";
    let (ua_private, ua_public, auth, sub) = generate_subscription(endpoint);
    let channel = WebPushChannel::new(generate_config()).unwrap();
    let expected_pub_b64 = channel.vapid_public_key().to_owned();
    let fake = HttpFake::new().route(Method::POST, endpoint, |_| FakeResponse::status(201));
    let (_, store, relay, state) = setup_relay(channel, &fake).await;

    let payload = json!({ "title": "Order Paid", "order_id": 99 });
    let msg = WebPushMessage::json(sub, &payload)
        .ttl(300)
        .topic("orders")
        .urgency(WebPushUrgency::High);
    store
        .notify(&recipient(), PushNotice { message: msg })
        .await
        .unwrap();

    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.delivered, report.dead_lettered),
        (1, 1, 0)
    );

    let sent = fake.sent();
    assert_eq!(sent.len(), 1);
    let req = &sent[0];
    assert_eq!(req.header("ttl"), Some("300"));
    assert_eq!(req.header("topic"), Some("orders"));
    assert_eq!(req.header("urgency"), Some("high"));
    assert_eq!(req.header("content-encoding"), Some("aes128gcm"));
    assert_eq!(req.header("content-type"), Some("application/octet-stream"));

    let auth_header = req.header("authorization").unwrap();
    let rest = auth_header.strip_prefix("vapid t=").unwrap();
    let (jwt, key_b64) = rest.split_once(", k=").unwrap();
    assert_eq!(key_b64, expected_pub_b64);
    let parts: Vec<&str> = jwt.split('.').collect();
    let pub_bytes = URL_SAFE_NO_PAD.decode(key_b64).unwrap();
    let sig_bytes = URL_SAFE_NO_PAD.decode(parts[2]).unwrap();
    VerifyPublicKey::new(&ECDSA_P256_SHA256_FIXED, &pub_bytes)
        .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig_bytes)
        .expect("VAPID JWT verifies");

    let body = req.body();
    let salt: [u8; 16] = body[0..16].try_into().unwrap();
    let as_public: [u8; 65] = body[21..86].try_into().unwrap();
    let peer = UnparsedPublicKey::new(&ECDH_P256, as_public.as_slice());
    let shared = agree_ephemeral(ua_private, &peer, |s| Ok::<_, ()>(s.to_vec()))
        .unwrap()
        .unwrap();
    let keys = derive_content_keys(&ua_public, &auth, &as_public, &shared, &salt).unwrap();
    let mut encrypted = body[86..].to_vec();
    let plain = LessSafeKey::new(UnboundKey::new(&AES_128_GCM, &*keys.cek).unwrap())
        .open_in_place(
            Nonce::assume_unique_for_key(*keys.nonce),
            Aad::empty(),
            &mut encrypted,
        )
        .unwrap();
    assert_eq!(*plain.last().unwrap(), 0x02);
    let decoded: Value = serde_json::from_slice(&plain[..plain.len() - 1]).unwrap();
    assert_eq!(decoded, payload);
}

#[tokio::test]
async fn webpush_gone_and_not_found_trigger_callback_and_drop_without_dead_letter() {
    for status in [410_u16, 404_u16] {
        let endpoint = "https://fcm.googleapis.com/fcm/send/expired-sub";
        let (_, _, _, sub) = generate_subscription(endpoint);
        let invalidated = Arc::new(Mutex::new(Vec::new()));
        let sink = invalidated.clone();
        let channel = WebPushChannel::new(generate_config())
            .unwrap()
            .on_invalid_subscription(move |_ctx, expired| {
                let sink = sink.clone();
                async move {
                    sink.lock().unwrap().push(expired);
                }
            });
        let fake = HttpFake::new().route(Method::POST, endpoint, move |_| {
            FakeResponse::status(status)
        });
        let (db, store, relay, state) = setup_relay(channel, &fake).await;

        let msg = WebPushMessage::text(sub.clone(), "hello");
        store
            .notify(&recipient(), PushNotice { message: msg })
            .await
            .unwrap();

        let report = relay.run_once(&state).await.unwrap();
        assert_eq!(
            (report.claimed, report.dropped, report.dead_lettered),
            (1, 1, 0),
            "status {status}"
        );
        assert_eq!(invalidated.lock().unwrap().as_slice(), &[sub]);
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
}

#[tokio::test]
async fn webpush_rate_limited_response_honors_retry_after_header() {
    let endpoint = "https://fcm.googleapis.com/fcm/send/throttled-sub";
    let (_, _, _, sub) = generate_subscription(endpoint);
    let channel = WebPushChannel::new(generate_config()).unwrap();
    let fake = HttpFake::new().route(Method::POST, endpoint, |_| {
        FakeResponse::status(429).header("retry-after", "180")
    });
    let (db, store, relay, state) = setup_relay(channel, &fake).await;

    let msg = WebPushMessage::text(sub, "hello");
    store
        .notify(&recipient(), PushNotice { message: msg })
        .await
        .unwrap();

    let before = now_ms();
    let report = relay.run_once(&state).await.unwrap();
    assert_eq!(
        (report.claimed, report.retried, report.dead_lettered),
        (1, 1, 0)
    );

    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            format!("SELECT lease_until, attempts FROM {OUTBOX_TABLE}"),
        ))
        .await
        .unwrap()
        .unwrap();
    let lease_until = row.try_get_by_index::<i64>(0).unwrap();
    let attempts = row.try_get_by_index::<i32>(1).unwrap();
    assert_eq!(attempts, 1);
    let wait_ms = lease_until - before;
    assert!(
        (179_000..=185_000).contains(&wait_ms),
        "expected ~180s Retry-After, got {wait_ms}ms"
    );
}

#[tokio::test]
async fn webpush_rejects_non_https_and_private_ip_ssrf_targets() {
    let channel = WebPushChannel::new(generate_config()).unwrap();
    let (_, _, _, http_sub) = generate_subscription("http://push.example.com/send");
    let state = AppState::default();
    let fake = HttpFake::new().allow_stray();
    state.insert("test", HttpClient::fake(&fake)).unwrap();
    let ctx = AppCtx::new(state);

    let delivery = ChannelDelivery {
        outbox_id: 1,
        notification_id: "n1".to_owned(),
        name: "alert".to_owned(),
        recipient: recipient(),
        body: WebPushMessage::text(http_sub, "hi").to_value(),
        attempts: 1,
    };
    let err = channel.deliver_outcome(&ctx, &delivery).await.unwrap_err();
    assert!(matches!(err, WebPushError::InvalidSubscription(_)));
    assert_eq!(err.code(), "notify_invalid_subscription");
    assert_eq!(err.class(), FailureClass::Settled);
    fake.assert_nothing_sent();

    let (_, _, _, ssrf_sub) = generate_subscription("https://127.0.0.1/latest/meta-data");
    let ssrf_delivery = ChannelDelivery {
        body: WebPushMessage::text(ssrf_sub, "hi").to_value(),
        ..delivery
    };
    let err = channel
        .deliver_outcome(&ctx, &ssrf_delivery)
        .await
        .unwrap_err();
    assert!(matches!(err, WebPushError::InvalidSubscription(_)));
    assert_eq!(err.code(), "notify_invalid_subscription");
    assert_eq!(err.class(), FailureClass::Settled);
}
