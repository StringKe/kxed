use super::*;
#[cfg(feature = "memory-store")]
use axum::body::Body;
#[cfg(feature = "memory-store")]
use axum::extract::Request;
#[cfg(feature = "memory-store")]
use axum::http::header::{COOKIE, SET_COOKIE};
#[cfg(feature = "memory-store")]
use axum::routing::get;
#[cfg(feature = "memory-store")]
use axum::Router;
#[cfg(feature = "memory-store")]
use http_body_util::BodyExt;
#[cfg(feature = "memory-store")]
use kxed_core::plugin::{HttpStage, Plugin, PluginFuture, PluginStart};
#[cfg(any(feature = "memory-store", feature = "redis"))]
use kxed_core::testing::PluginHarness;
use kxed_core::ConfigLoader;
use time::OffsetDateTime;
#[cfg(feature = "memory-store")]
use tower::ServiceExt;
#[cfg(feature = "memory-store")]
use tower_sessions::session::{Id, Record};

#[cfg(feature = "memory-store")]
async fn counter(session: Session) -> String {
    let value = session.get::<u64>("counter").await.unwrap().unwrap_or(0);
    session.insert("counter", value + 1).await.unwrap();
    value.to_string()
}

#[cfg(feature = "memory-store")]
async fn oversized_record(session: Session) -> &'static str {
    session.insert("blob", "x".repeat(512)).await.unwrap();
    "stored"
}

#[cfg(feature = "memory-store")]
#[tokio::test]
async fn memory_sessions_persist_and_emit_secure_cookie_attributes() {
    let router = Router::new().route("/", get(counter));
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let router = running.http().unwrap();
    assert!(running.websocket().is_none());

    let first = router.clone().oneshot(request(None)).await.unwrap();
    let set_cookie = first
        .headers()
        .get(SET_COOKIE)
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_eq!(body(first.into_body()).await, "0");
    for attribute in [
        "id=",
        "HttpOnly",
        "Secure",
        "SameSite=Strict",
        "Path=/",
        "Max-Age=86400",
    ] {
        assert!(
            set_cookie.contains(attribute),
            "missing {attribute}: {set_cookie}"
        );
    }

    let cookie = set_cookie.split(';').next().unwrap();
    let second = router.oneshot(request(Some(cookie))).await.unwrap();
    assert_eq!(body(second.into_body()).await, "1");
    running.shutdown().await.unwrap();
}

#[cfg(feature = "memory-store")]
#[tokio::test]
async fn memory_store_enforces_capacity_and_record_expiry() {
    let store = MokaStore::new(Some(1));
    let mut first = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
    store.create(&mut first).await.unwrap();
    let mut ids = vec![first.id];
    for _ in 0..128 {
        let mut next = record(OffsetDateTime::now_utc() + time::Duration::minutes(1));
        store.create(&mut next).await.unwrap();
        ids.push(next.id);
    }
    let mut retained = 0;
    for id in ids {
        retained += usize::from(store.load(&id).await.unwrap().is_some());
    }
    assert!(retained <= 1, "retained {retained} sessions");

    let store = MokaStore::new(Some(1));
    let mut expiring = record(OffsetDateTime::now_utc() + time::Duration::milliseconds(10));
    store.create(&mut expiring).await.unwrap();
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    assert!(store.load(&expiring.id).await.unwrap().is_none());
}

#[cfg(feature = "memory-store")]
#[tokio::test]
async fn oversized_session_record_fails_the_request_without_a_cookie() {
    let router = Router::new().route("/", get(oversized_record));
    let mut running = PluginHarness::new()
        .config_override("session.max_record_bytes", 256)
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap();
    let response = running
        .http()
        .unwrap()
        .oneshot(request(None))
        .await
        .unwrap();
    assert_eq!(
        response.status(),
        axum::http::StatusCode::INTERNAL_SERVER_ERROR
    );
    assert!(response.headers().get(SET_COOKIE).is_none());
    running.shutdown().await.unwrap();
}

#[test]
fn zero_memory_capacity_is_rejected() {
    let repository = ConfigLoader::testing()
        .with_override("session.memory.max_capacity", 0)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<SessionConfig>()
        .err()
        .expect("zero memory capacity must fail");
    assert!(error.to_string().contains("memory.max_capacity"));
}

#[cfg(feature = "memory-store")]
#[tokio::test]
async fn combined_memory_payload_budget_is_rejected_at_startup() {
    let error = PluginHarness::new()
        .config_override("session.memory.max_capacity", 16_385)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("combined memory payload budget must fail")
        .to_string();
    assert!(error.contains("256 MiB payload budget"), "{error}");
}

#[test]
fn oversized_cookie_fields_and_noncanonical_domain_are_rejected() {
    for (path, value) in [
        ("session.cookie.name", "n".repeat(129)),
        ("session.cookie.path", format!("/{}", "p".repeat(1_024))),
        ("session.cookie.domain", ".example.com".to_owned()),
        ("session.cookie.domain", "bad_label.example".to_owned()),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(path, value)
            .unwrap()
            .load()
            .unwrap();
        assert!(repository.section::<SessionConfig>().is_err(), "{path}");
    }
}

#[test]
fn cookie_key_and_expiry_boundaries_are_rejected() {
    let key = ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", "signed")
        .unwrap()
        .with_override("session.cookie.protection.key_base64", "secret key")
        .unwrap()
        .load()
        .unwrap();
    let message = key
        .section::<SessionConfig>()
        .err()
        .expect("whitespace key must fail")
        .to_string();
    assert!(message.contains("contains whitespace"), "{message}");

    let oversized_key = ConfigLoader::testing()
        .with_override("session.cookie.protection.mode", "private")
        .unwrap()
        .with_override("session.cookie.protection.key_base64", "a".repeat(4_097))
        .unwrap()
        .load()
        .unwrap();
    let message = oversized_key
        .section::<SessionConfig>()
        .err()
        .expect("oversized key must fail")
        .to_string();
    assert!(message.contains("exceeds 4096 bytes"), "{message}");

    let relative = ConfigLoader::testing()
        .with_override("session.expiry.seconds", 31_536_001_u64)
        .unwrap()
        .load()
        .unwrap();
    assert!(relative.section::<SessionConfig>().is_err());

    let absolute = ConfigLoader::testing()
        .with_override("session.expiry.kind", "at_unix_timestamp")
        .unwrap()
        .with_override(
            "session.expiry.unix_timestamp",
            OffsetDateTime::now_utc().unix_timestamp() + 31_536_001,
        )
        .unwrap()
        .load()
        .unwrap();
    assert!(absolute.section::<SessionConfig>().is_err());
}

#[cfg(feature = "memory-store")]
struct ConflictingSessionStage;

#[cfg(feature = "memory-store")]
impl Plugin for ConflictingSessionStage {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move { ctx.http_transform(HttpStage::Session, |graphs| graphs) })
    }
}

#[cfg(feature = "memory-store")]
#[tokio::test]
async fn session_stage_is_a_singleton() {
    let error = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(ConflictingSessionStage)
        .boot()
        .await
        .err()
        .expect("duplicate session stage must fail")
        .to_string();
    assert!(error.contains("HTTP stage Session"), "{error}");
}

#[cfg(feature = "memory-store")]
#[tokio::test]
async fn invalid_cookie_key_is_rejected_without_disclosure() {
    let secret = "not-base64-super-secret";
    let message = PluginHarness::new()
        .config_override("session.cookie.protection.mode", "signed")
        .config_override("session.cookie.protection.key_base64", secret)
        .plugin(SessionPlugin::new())
        .boot()
        .await
        .err()
        .expect("invalid session key must fail")
        .to_string();
    assert!(message.contains("session cookie protection key"));
    assert!(!message.contains(secret));
}

#[cfg(feature = "redis")]
#[tokio::test]
async fn redis_sessions_require_the_shared_redis_plugin() {
    let error = PluginHarness::new()
        .plugin(SessionPlugin::redis())
        .boot()
        .await
        .err()
        .expect("missing Redis capability must fail")
        .to_string();
    assert!(error.contains("RedisCapability"), "{error}");
}

#[test]
fn unsafe_same_site_configuration_is_rejected() {
    let repository = ConfigLoader::testing()
        .with_override("session.cookie.same_site", "none")
        .unwrap()
        .with_override("session.cookie.secure", false)
        .unwrap()
        .load()
        .unwrap();
    let error = repository
        .section::<SessionConfig>()
        .err()
        .expect("unsafe SameSite configuration must fail");
    assert!(error.to_string().contains("SameSite=None"));
}

#[cfg(feature = "memory-store")]
fn request(cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().uri("/");
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

#[cfg(feature = "memory-store")]
async fn body(body: Body) -> String {
    let bytes = body.collect().await.unwrap().to_bytes();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[cfg(feature = "memory-store")]
fn record(expiry_date: OffsetDateTime) -> Record {
    Record {
        id: Id::default(),
        data: Default::default(),
        expiry_date,
    }
}
