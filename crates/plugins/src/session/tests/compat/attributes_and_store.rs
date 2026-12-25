use super::{
    compat_router, cookie_pair, derive_native_cookie_key, fixed_app_key, fixed_app_key_b64,
    native_issue_cookie, native_read_cookie, parse_set_cookie, read_body, request_to,
    set_cookie_header,
};
use crate::session::{
    LoadedRecord, MemorySessionStore, SessionBackend, SessionClass, SessionKey, SessionPlugin,
    StoredRecord,
};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::str::FromStr;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_cookies::cookie::SameSite;
use tower_sessions::session::{Id, Record};

async fn boot_with_custom_cookie(
    backend: &str,
    protection_mode: Option<&str>,
    store: Option<MemorySessionStore>,
    seed: u8,
) -> RunningPluginHarness {
    let mut harness = PluginHarness::new()
        .config_override("session.cookie.name", "kxed_sid")
        .config_override("session.cookie.domain", "example.com")
        .config_override("session.cookie.path", "/app")
        .config_override("session.cookie.same_site", "lax")
        .config_override("session.cookie.secure", true)
        .config_override("session.cookie.http_only", true)
        .config_override("session.expiry.kind", "on_inactivity")
        .config_override("session.expiry.duration", "1h")
        .config_override("app.key", fixed_app_key_b64(seed));
    if store.is_none() {
        harness = harness.config_override("session.backend", backend);
    }
    if let Some(mode) = protection_mode {
        harness = harness.config_override("session.cookie.protection.mode", mode);
    }
    let plugin = match store {
        Some(store) => SessionPlugin::backend(store),
        None => SessionPlugin::new(),
    };
    harness
        .plugin(plugin)
        .boot_http(compat_router(), None)
        .await
        .unwrap()
}

/// 真实 `tower_sessions::session::Id` 线格式对齐：22 字节 URL_SAFE_NO_PAD base64 小端 16B、JSON 整数与 SHA-256 存储键。
#[test]
fn session_id_wire_format_matches_real_tower_sessions_id() {
    let samples = [
        0_i128,
        1_i128,
        -1_i128,
        i128::MIN,
        i128::MAX,
        Id::default().0,
    ];
    for raw in samples {
        let id = Id(raw);
        let text = id.to_string();
        assert_eq!(text.len(), 22);

        let mut expected = [0u8; 22];
        URL_SAFE_NO_PAD
            .encode_slice(raw.to_le_bytes(), &mut expected)
            .unwrap();
        assert_eq!(text.as_bytes(), &expected);
        assert_eq!(Id::from_str(&text).unwrap(), id);

        let json_text = serde_json::to_string(&id).unwrap();
        assert_eq!(json_text, raw.to_string());
        assert_eq!(serde_json::from_str::<Id>(&json_text).unwrap(), id);

        let expected_hex = const_hex::encode(Sha256::digest(text.as_bytes()));
        assert_eq!(SessionKey::of(&id).to_string(), expected_hex);
    }
}

/// 严格校验 `Set-Cookie` 全部属性（Path/Domain/SameSite/Secure/HttpOnly/Max-Age）以及注销删除 Cookie 时的写法。
#[tokio::test]
async fn set_cookie_attributes_and_flush_deletion_contract() {
    // 1. 存库模式（signed + private）
    for mode in ["signed", "private"] {
        let store = MemorySessionStore::new(16, 16);
        let mut running = boot_with_custom_cookie("memory", Some(mode), Some(store), 51).await;
        let router = running.http().unwrap();

        let issued = router
            .clone()
            .oneshot(request_to("/set", None))
            .await
            .unwrap();
        let raw_issued = set_cookie_header(&issued);
        let parsed = parse_set_cookie(&raw_issued);
        assert_eq!(parsed.name(), "kxed_sid", "{mode}: {raw_issued}");
        assert_eq!(parsed.domain(), Some("example.com"), "{mode}: {raw_issued}");
        assert_eq!(parsed.path(), Some("/app"), "{mode}: {raw_issued}");
        assert_eq!(
            parsed.same_site(),
            Some(SameSite::Lax),
            "{mode}: {raw_issued}"
        );
        assert_eq!(parsed.secure(), Some(true), "{mode}: {raw_issued}");
        assert_eq!(parsed.http_only(), Some(true), "{mode}: {raw_issued}");
        let max_age = parsed.max_age().expect("issued cookie must have Max-Age");
        assert!(
            max_age > time::Duration::seconds(3_500) && max_age <= time::Duration::seconds(3_600),
            "{mode}: unexpected max_age {max_age:?} in {raw_issued}"
        );

        let pair = cookie_pair(&raw_issued);
        let flushed = router
            .oneshot(request_to("/flush", Some(&pair)))
            .await
            .unwrap();
        let raw_clear = set_cookie_header(&flushed);
        let clear = parse_set_cookie(&raw_clear);
        assert_eq!(clear.name(), "kxed_sid", "{mode}: {raw_clear}");
        assert!(clear.value().is_empty(), "{mode}: {raw_clear}");
        assert_eq!(clear.domain(), Some("example.com"), "{mode}: {raw_clear}");
        assert_eq!(clear.path(), Some("/app"), "{mode}: {raw_clear}");
        // tower-sessions 存库模式 flush 通过 CookieJar::remove 仅写 Name/Domain/Path/Max-Age/Expires，
        // 实测不附带 SameSite/Secure/HttpOnly（无状态 cookie 后端则完整附带）。
        assert_eq!(clear.same_site(), None, "{mode}: {raw_clear}");
        assert_eq!(clear.secure(), None, "{mode}: {raw_clear}");
        assert_eq!(clear.http_only(), None, "{mode}: {raw_clear}");
        assert_eq!(
            clear.max_age(),
            Some(time::Duration::ZERO),
            "{mode}: {raw_clear}"
        );
        let clear_expires = clear
            .expires_datetime()
            .expect("removal cookie must set past Expires");
        assert!(
            clear_expires < OffsetDateTime::now_utc() - time::Duration::days(300),
            "{mode}: expected past Expires (~1y ago from make_removal), got {clear_expires:?} in {raw_clear}"
        );

        running.shutdown().await.unwrap();
    }

    // 2. 无状态 cookie 后端
    let mut running = boot_with_custom_cookie("cookie", None, None, 52).await;
    let router = running.http().unwrap();

    let issued = router
        .clone()
        .oneshot(request_to("/set", None))
        .await
        .unwrap();
    let raw_issued = set_cookie_header(&issued);
    let parsed = parse_set_cookie(&raw_issued);
    assert_eq!(parsed.name(), "kxed_sid", "{raw_issued}");
    assert_eq!(parsed.domain(), Some("example.com"), "{raw_issued}");
    assert_eq!(parsed.path(), Some("/app"), "{raw_issued}");
    assert_eq!(parsed.same_site(), Some(SameSite::Lax), "{raw_issued}");
    assert_eq!(parsed.secure(), Some(true), "{raw_issued}");
    assert_eq!(parsed.http_only(), Some(true), "{raw_issued}");
    let max_age = parsed
        .max_age()
        .expect("stateless cookie must have Max-Age");
    assert!(
        max_age > time::Duration::seconds(3_500) && max_age <= time::Duration::seconds(3_600),
        "unexpected max_age {max_age:?} in {raw_issued}"
    );

    let pair = cookie_pair(&raw_issued);
    let flushed = router
        .oneshot(request_to("/flush", Some(&pair)))
        .await
        .unwrap();
    let raw_clear = set_cookie_header(&flushed);
    let clear = parse_set_cookie(&raw_clear);
    assert_eq!(clear.name(), "kxed_sid", "{raw_clear}");
    assert!(clear.value().is_empty(), "{raw_clear}");
    assert_eq!(clear.domain(), Some("example.com"), "{raw_clear}");
    assert_eq!(clear.path(), Some("/app"), "{raw_clear}");
    assert_eq!(clear.same_site(), Some(SameSite::Lax), "{raw_clear}");
    assert_eq!(clear.secure(), Some(true), "{raw_clear}");
    assert_eq!(clear.http_only(), Some(true), "{raw_clear}");
    assert_eq!(clear.max_age(), Some(time::Duration::ZERO), "{raw_clear}");

    running.shutdown().await.unwrap();
}

/// 存库模式下的存储键（SHA-256 hex）与记录内容格式（`id = Id(0)` JSON）新旧双向互读。
#[tokio::test]
async fn store_mode_storage_key_and_record_format_interop() {
    let app_key = fixed_app_key(61);
    let native_key = derive_native_cookie_key(&app_key);

    for (mode, private) in [("signed", false), ("private", true)] {
        let store = MemorySessionStore::new(16, 16);
        let mut running = PluginHarness::new()
            .config_override("session.cookie.protection.mode", mode)
            .config_override("app.key", fixed_app_key_b64(61))
            .plugin(SessionPlugin::backend(store.clone()))
            .boot_http(compat_router(), None)
            .await
            .unwrap();
        let router = running.http().unwrap();

        // 1. 真实旧版写入 -> 新版纯 cookie 0.18 解 ID -> 独立 SHA-256 查库校验落库字节格式
        let res = router
            .clone()
            .oneshot(request_to("/set", None))
            .await
            .unwrap();
        let pair = cookie_pair(&set_cookie_header(&res));
        let real_id_str = read_body(res).await.split_once('|').unwrap().1.to_owned();

        let native_id_str = native_read_cookie(&native_key, private, &pair, "id").unwrap();
        assert_eq!(native_id_str, real_id_str, "{mode}");
        let id: Id = native_id_str.parse().unwrap();

        let digest_hex = const_hex::encode(Sha256::digest(native_id_str.as_bytes()));
        let key = SessionKey::from_str(&digest_hex).unwrap();
        assert_eq!(key, SessionKey::of(&id), "{mode}");

        let LoadedRecord::Encoded(raw_bytes) = store.load(key, 16_384).await.unwrap() else {
            panic!("{mode}: expected encoded session record in store");
        };
        let record: Record = serde_json::from_slice(&raw_bytes).unwrap();
        assert_eq!(record.id, Id(0), "stored record must zero out plaintext id");
        assert_eq!(record.data.get("counter"), Some(&json!(1)), "{mode}");
        assert_eq!(record.data.get("user"), Some(&json!("alice")), "{mode}");
        assert!(record.expiry_date > OffsetDateTime::now_utc(), "{mode}");

        // 2. 新版独立写库 + 纯 cookie 0.18 签发 -> 真实旧版 SessionPlugin 读出
        let native_id = Id::default();
        let native_key_hex = const_hex::encode(Sha256::digest(native_id.to_string().as_bytes()));
        let storage_key = SessionKey::from_str(&native_key_hex).unwrap();
        let expiry = OffsetDateTime::now_utc() + time::Duration::hours(1);
        let mut data = HashMap::new();
        data.insert("counter".to_owned(), json!(42));
        data.insert("user".to_owned(), json!("dave"));
        let raw_record = Record {
            id: Id(0),
            data,
            expiry_date: expiry,
        };
        let stored = StoredRecord {
            bytes: serde_json::to_vec(&raw_record).unwrap(),
            expiry,
            class: SessionClass::Anonymous,
        };
        assert!(store.create(storage_key, &stored).await.unwrap());

        let issued_pair = cookie_pair(&native_issue_cookie(
            &native_key,
            private,
            "id",
            &native_id.to_string(),
        ));
        let res = router
            .oneshot(request_to("/get", Some(&issued_pair)))
            .await
            .unwrap();
        assert_eq!(
            read_body(res).await,
            format!("42|dave|{native_id}"),
            "{mode}"
        );

        running.shutdown().await.unwrap();
    }
}
