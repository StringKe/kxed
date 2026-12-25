use super::{
    compat_router, cookie_pair, derive_native_cookie_key, fixed_app_key, fixed_app_key_b64,
    native_read_cookie, parse_set_cookie, read_body, request_to, set_cookie_header,
};
use crate::session::cookie_keys::CookieSessionKeys;
use crate::session::store::cookie::cipher::CookieSessionCipher;
use crate::session::{
    LoadedRecord, MemorySessionStore, SessionBackend, SessionClass, SessionKey, SessionPlugin,
    StoredRecord,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::str::FromStr;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_cookies::cookie::SameSite;
use tower_sessions::session::{Id, Record};

const GENERATED_BY_COMMIT: &str = "656f13987";
const CURRENT_KEY_SEED: u8 = 71;
const PREVIOUS_KEY_SEED: u8 = 70;
const COOKIE_NAME: &str = "kxed_sid";
const COOKIE_DOMAIN: &str = "example.com";
const COOKIE_PATH: &str = "/app";
// `SessionConfig` 的 `MAX_SESSION_LIFETIME` 上限为 365.25 天，使用合法最大整天数 `365d`。
const LONG_EXPIRY: &str = "365d";
const FIXTURE_REL_PATH: &str =
    "src/session/tests/compat/fixtures/legacy_session_cookies_656f13987.json";

#[derive(Debug, Deserialize, Serialize)]
struct LegacySessionCookiesFixture {
    generated_by_commit: String,
    notice: String,
    current_key_seed: u8,
    previous_key_seed: u8,
    cookie_name: String,
    cookie_domain: String,
    cookie_path: String,
    expiry_duration: String,
    signed: StoreModeFixture,
    private: StoreModeFixture,
    stateless: StatelessModeFixture,
}

#[derive(Debug, Deserialize, Serialize)]
struct StoreModeFixture {
    current: StoreEntry,
    previous: StoreEntry,
}

#[derive(Debug, Deserialize, Serialize)]
struct StoreEntry {
    set_cookie: String,
    session_id: String,
    storage_key: String,
    stored_record_json: String,
}

#[derive(Debug, Deserialize, Serialize)]
struct StatelessModeFixture {
    current_set_cookie: String,
    previous_set_cookie: String,
    current_session_id: String,
    previous_session_id: String,
    captured_at_unix: i64,
}

fn fixture_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(FIXTURE_REL_PATH)
}

async fn boot_fixture_plugin(
    backend: &str,
    protection_mode: Option<&str>,
    store: Option<MemorySessionStore>,
    seed: u8,
    previous_seeds: &[u8],
) -> RunningPluginHarness {
    let previous: Vec<String> = previous_seeds
        .iter()
        .map(|s| fixed_app_key_b64(*s))
        .collect();
    let mut harness = PluginHarness::new()
        .config_override("session.cookie.name", COOKIE_NAME)
        .config_override("session.cookie.domain", COOKIE_DOMAIN)
        .config_override("session.cookie.path", COOKIE_PATH)
        .config_override("session.cookie.same_site", "lax")
        .config_override("session.cookie.secure", true)
        .config_override("session.cookie.http_only", true)
        .config_override("session.expiry.kind", "on_inactivity")
        .config_override("session.expiry.duration", LONG_EXPIRY)
        .config_override("session.anonymous.ttl", LONG_EXPIRY)
        .config_override("app.key", fixed_app_key_b64(seed))
        .config_override("app.previous_keys", previous);
    if store.is_none() {
        harness = harness.config_override("session.backend", backend);
    }
    if let Some(mode) = protection_mode {
        harness = harness.config_override("session.cookie.protection.mode", mode);
    }
    let plugin = store.map_or_else(SessionPlugin::new, SessionPlugin::backend);
    harness
        .plugin(plugin)
        .boot_http(compat_router(), None)
        .await
        .unwrap()
}

async fn capture_store_entry(mode: &str, seed: u8) -> StoreEntry {
    let store = MemorySessionStore::new(16, 16);
    let mut running =
        boot_fixture_plugin("memory", Some(mode), Some(store.clone()), seed, &[]).await;
    let res = running
        .http()
        .unwrap()
        .oneshot(request_to("/set", None))
        .await
        .unwrap();
    let set_cookie = set_cookie_header(&res);
    let session_id = read_body(res).await.split_once('|').unwrap().1.to_owned();
    let key = SessionKey::of(&session_id.parse::<Id>().unwrap());
    let LoadedRecord::Encoded(bytes) = store.load(key, 16_384).await.unwrap() else {
        panic!("{mode}: expected encoded record in store");
    };
    running.shutdown().await.unwrap();
    StoreEntry {
        set_cookie,
        session_id,
        storage_key: key.to_string(),
        stored_record_json: String::from_utf8(bytes).unwrap(),
    }
}

async fn capture_stateless_entry(seed: u8) -> (String, String) {
    let mut running = boot_fixture_plugin("cookie", None, None, seed, &[]).await;
    let res = running
        .http()
        .unwrap()
        .oneshot(request_to("/set", None))
        .await
        .unwrap();
    let set_cookie = set_cookie_header(&res);
    let session_id = read_body(res).await.split_once('|').unwrap().1.to_owned();
    running.shutdown().await.unwrap();
    (set_cookie, session_id)
}

fn assert_cookie_attrs(raw: &str, label: &str) {
    let parsed = parse_set_cookie(raw);
    assert_eq!(parsed.name(), COOKIE_NAME, "{label}: {raw}");
    assert_eq!(parsed.domain(), Some(COOKIE_DOMAIN), "{label}: {raw}");
    assert_eq!(parsed.path(), Some(COOKIE_PATH), "{label}: {raw}");
    assert_eq!(parsed.same_site(), Some(SameSite::Lax), "{label}: {raw}");
    assert_eq!(parsed.secure(), Some(true), "{label}: {raw}");
    assert_eq!(parsed.http_only(), Some(true), "{label}: {raw}");
}

async fn seed_record(store: &MemorySessionStore, entry: &StoreEntry) {
    let record: Record = serde_json::from_str(&entry.stored_record_json).unwrap();
    assert_eq!(record.id, Id(0));
    assert_eq!(record.data.get("counter"), Some(&json!(1)));
    assert_eq!(record.data.get("user"), Some(&json!("alice")));
    let key = SessionKey::from_str(&entry.storage_key).unwrap();
    let stored = StoredRecord {
        bytes: entry.stored_record_json.as_bytes().to_vec(),
        expiry: record.expiry_date,
        class: SessionClass::Anonymous,
    };
    assert!(store.create(key, &stored).await.unwrap());
}

/// 仅允许在 `axum 0.8.9` 基线版本上手动执行以生成固定样例，不得由新实现重新生成。
#[tokio::test]
#[ignore = "golden fixture generator; run only on legacy axum 0.8.9 baseline"]
async fn capture_legacy_session_cookies_fixture() {
    let signed = StoreModeFixture {
        current: capture_store_entry("signed", CURRENT_KEY_SEED).await,
        previous: capture_store_entry("signed", PREVIOUS_KEY_SEED).await,
    };
    let private = StoreModeFixture {
        current: capture_store_entry("private", CURRENT_KEY_SEED).await,
        previous: capture_store_entry("private", PREVIOUS_KEY_SEED).await,
    };
    let captured_at_unix = OffsetDateTime::now_utc().unix_timestamp();
    let (current_set_cookie, current_session_id) = capture_stateless_entry(CURRENT_KEY_SEED).await;
    let (previous_set_cookie, previous_session_id) =
        capture_stateless_entry(PREVIOUS_KEY_SEED).await;

    let fixture = LegacySessionCookiesFixture {
        generated_by_commit: GENERATED_BY_COMMIT.to_owned(),
        notice: "只允许由 axum 0.8.9 版本产出，不得用新实现重新生成".to_owned(),
        current_key_seed: CURRENT_KEY_SEED,
        previous_key_seed: PREVIOUS_KEY_SEED,
        cookie_name: COOKIE_NAME.to_owned(),
        cookie_domain: COOKIE_DOMAIN.to_owned(),
        cookie_path: COOKIE_PATH.to_owned(),
        expiry_duration: LONG_EXPIRY.to_owned(),
        signed,
        private,
        stateless: StatelessModeFixture {
            current_set_cookie,
            previous_set_cookie,
            current_session_id,
            previous_session_id,
            captured_at_unix,
        },
    };
    let path = fixture_path();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        serde_json::to_string_pretty(&fixture).unwrap() + "\n",
    )
    .unwrap();
}

/// 读取 `656f13987` 固化的 6 条真实 `Set-Cookie`，校验当前 `SessionPlugin` 与纯 `cookie 0.18` 均可解开、属性一致且旧密钥触发重签。
#[tokio::test]
async fn golden_fixture_legacy_cookies_decode_and_rotate_with_current_plugin() {
    let raw = fs::read_to_string(fixture_path())
        .expect("golden fixture legacy_session_cookies_656f13987.json must exist");
    let fx: LegacySessionCookiesFixture = serde_json::from_str(&raw).unwrap();
    assert_eq!(fx.generated_by_commit, GENERATED_BY_COMMIT);
    assert_eq!(
        (fx.current_key_seed, fx.previous_key_seed),
        (CURRENT_KEY_SEED, PREVIOUS_KEY_SEED)
    );

    let cur_key = derive_native_cookie_key(&fixed_app_key(fx.current_key_seed));
    let prev_key = derive_native_cookie_key(&fixed_app_key(fx.previous_key_seed));

    for (mode, private, pair_fx) in [
        ("signed", false, &fx.signed),
        ("private", true, &fx.private),
    ] {
        assert_cookie_attrs(&pair_fx.current.set_cookie, mode);
        assert_cookie_attrs(&pair_fx.previous.set_cookie, mode);

        let cur_pair = cookie_pair(&pair_fx.current.set_cookie);
        let prev_pair = cookie_pair(&pair_fx.previous.set_cookie);
        assert_eq!(
            native_read_cookie(&cur_key, private, &cur_pair, COOKIE_NAME).as_deref(),
            Some(pair_fx.current.session_id.as_str())
        );
        assert_eq!(
            native_read_cookie(&prev_key, private, &prev_pair, COOKIE_NAME).as_deref(),
            Some(pair_fx.previous.session_id.as_str())
        );

        let store = MemorySessionStore::new(16, 16);
        seed_record(&store, &pair_fx.current).await;
        seed_record(&store, &pair_fx.previous).await;
        let mut running = boot_fixture_plugin(
            "memory",
            Some(mode),
            Some(store),
            fx.current_key_seed,
            &[fx.previous_key_seed],
        )
        .await;
        let router = running.http().unwrap();

        let cur_res = router
            .clone()
            .oneshot(request_to("/get", Some(&cur_pair)))
            .await
            .unwrap();
        assert_eq!(
            read_body(cur_res).await,
            format!("1|alice|{}", pair_fx.current.session_id)
        );

        let prev_res = router
            .oneshot(request_to("/get", Some(&prev_pair)))
            .await
            .unwrap();
        let rotated_sc = set_cookie_header(&prev_res);
        assert_cookie_attrs(&rotated_sc, mode);
        assert_eq!(
            read_body(prev_res).await,
            format!("1|alice|{}", pair_fx.previous.session_id)
        );
        let rotated_pair = cookie_pair(&rotated_sc);
        assert_ne!(
            rotated_pair, prev_pair,
            "{mode}: previous key cookie must reissue"
        );
        assert_eq!(
            native_read_cookie(&cur_key, private, &rotated_pair, COOKIE_NAME).as_deref(),
            Some(pair_fx.previous.session_id.as_str())
        );
        assert_eq!(
            native_read_cookie(&prev_key, private, &rotated_pair, COOKIE_NAME),
            None
        );
        running.shutdown().await.unwrap();
    }

    let st = &fx.stateless;
    assert_cookie_attrs(&st.current_set_cookie, "stateless-current");
    assert_cookie_attrs(&st.previous_set_cookie, "stateless-previous");
    let cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: fixed_app_key(fx.current_key_seed),
        previous: vec![fixed_app_key(fx.previous_key_seed)],
    });
    let now = OffsetDateTime::now_utc()
        .unix_timestamp()
        .max(st.captured_at_unix);
    let cur_opened = cipher
        .unseal(
            COOKIE_NAME,
            parse_set_cookie(&st.current_set_cookie).value(),
            now,
        )
        .unwrap();
    assert!(!cur_opened.reissue);
    assert_eq!(cur_opened.payload.id.to_string(), st.current_session_id);
    let prev_opened = cipher
        .unseal(
            COOKIE_NAME,
            parse_set_cookie(&st.previous_set_cookie).value(),
            now,
        )
        .unwrap();
    assert!(prev_opened.reissue);
    assert_eq!(prev_opened.payload.id.to_string(), st.previous_session_id);

    let mut running = boot_fixture_plugin(
        "cookie",
        None,
        None,
        fx.current_key_seed,
        &[fx.previous_key_seed],
    )
    .await;
    let router = running.http().unwrap();
    let cur_res = router
        .clone()
        .oneshot(request_to(
            "/get",
            Some(&cookie_pair(&st.current_set_cookie)),
        ))
        .await
        .unwrap();
    assert_eq!(
        read_body(cur_res).await,
        format!("1|alice|{}", st.current_session_id)
    );

    let prev_res = router
        .oneshot(request_to(
            "/get",
            Some(&cookie_pair(&st.previous_set_cookie)),
        ))
        .await
        .unwrap();
    let rotated_sc = set_cookie_header(&prev_res);
    assert_cookie_attrs(&rotated_sc, "stateless-rotated");
    assert_eq!(
        read_body(prev_res).await,
        format!("1|alice|{}", st.previous_session_id)
    );
    let cur_only = CookieSessionCipher::new(CookieSessionKeys {
        current: fixed_app_key(fx.current_key_seed),
        previous: Vec::new(),
    });
    let reopened = cur_only
        .unseal(COOKIE_NAME, parse_set_cookie(&rotated_sc).value(), now)
        .unwrap();
    assert!(!reopened.reissue);
    assert_eq!(reopened.payload.id.to_string(), st.previous_session_id);
    running.shutdown().await.unwrap();
}
