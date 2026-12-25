use super::{
    boot_stateless, compat_router, cookie_pair, derive_native_cookie_key, fixed_app_key,
    fixed_app_key_b64, native_issue_cookie, native_read_cookie, parse_set_cookie, read_body,
    request_to, set_cookie_header, tamper_cookie_pair,
};
use crate::session::cookie_keys::CookieSessionKeys;
use crate::session::store::cookie::cipher::{CookiePayload, CookieSessionCipher};
use crate::session::{
    MemorySessionStore, SessionBackend, SessionClass, SessionKey, SessionPlugin, StoredRecord,
};
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use serde_json::json;
use std::collections::HashMap;
use time::OffsetDateTime;
use tower::ServiceExt;
use tower_sessions::session::{Id, Record};

async fn boot_store_mode(
    store: &MemorySessionStore,
    mode: &str,
    seed: u8,
    previous_seeds: &[u8],
) -> RunningPluginHarness {
    let previous: Vec<String> = previous_seeds
        .iter()
        .map(|s| fixed_app_key_b64(*s))
        .collect();
    PluginHarness::new()
        .config_override("session.cookie.protection.mode", mode)
        .config_override("app.key", fixed_app_key_b64(seed))
        .config_override("app.previous_keys", previous)
        .plugin(SessionPlugin::backend(store.clone()))
        .boot_http(compat_router(), None)
        .await
        .unwrap()
}

/// 真实旧版 `SessionPlugin`（signed / private）产出 Set-Cookie -> 新版纯 `cookie 0.18` 读取与安全边界校验。
#[tokio::test]
async fn legacy_session_plugin_to_native_cookie_signed_and_private() {
    let current_app_key = fixed_app_key(11);
    let wrong_app_key = fixed_app_key(99);
    let native_key = derive_native_cookie_key(&current_app_key);
    let wrong_key = derive_native_cookie_key(&wrong_app_key);

    for (mode, private) in [("signed", false), ("private", true)] {
        let store = MemorySessionStore::new(16, 16);
        let mut running = boot_store_mode(&store, mode, 11, &[]).await;
        let router = running.http().unwrap();

        let res = router.oneshot(request_to("/set", None)).await.unwrap();
        let raw_set_cookie = set_cookie_header(&res);
        let pair = cookie_pair(&raw_set_cookie);
        let text = read_body(res).await;
        let (count, real_id_str) = text.split_once('|').unwrap();
        assert_eq!(count, "1", "{mode}");
        let real_id: Id = real_id_str.parse().expect("real session id must parse");

        if private {
            assert!(
                !pair.contains(real_id_str),
                "private cookie leaks plaintext id"
            );
        }

        // 新版纯 cookie 0.18 从真实 Set-Cookie 解出 session id
        let req_header = format!("theme=dark; {pair}; lang=zh");
        let recovered = native_read_cookie(&native_key, private, &req_header, "id")
            .expect("native cookie 0.18 must read legacy SessionPlugin cookie");
        assert_eq!(recovered, real_id_str, "{mode}");
        assert_eq!(recovered.parse::<Id>().unwrap(), real_id, "{mode}");

        // 安全边界：错误密钥、篡改密文均拒绝；private 模式额外校验换名（AEAD AAD 绑定 cookie name）
        assert_eq!(
            native_read_cookie(&wrong_key, private, &req_header, "id"),
            None
        );
        if private {
            let renamed = pair.replacen("id=", "other_id=", 1);
            assert_eq!(
                native_read_cookie(&native_key, private, &renamed, "other_id"),
                None
            );
        }
        let tampered = tamper_cookie_pair(&pair);
        assert_eq!(
            native_read_cookie(&native_key, private, &tampered, "id"),
            None
        );

        running.shutdown().await.unwrap();
    }
}

/// 真实旧版 `SessionPlugin`（无状态 `backend = "cookie"`）产出 Set-Cookie -> 新版纯 `cookie 0.18` + `CookieSessionCipher` 解封。
#[tokio::test]
async fn legacy_session_plugin_to_native_cookie_stateless_backend() {
    let mut running = boot_stateless(21, &[]).await;
    let res = running
        .http()
        .unwrap()
        .oneshot(request_to("/set", None))
        .await
        .unwrap();
    let raw_set_cookie = set_cookie_header(&res);
    let text = read_body(res).await;
    let (count, real_id_str) = text.split_once('|').unwrap();
    assert_eq!(count, "1");
    let real_id: Id = real_id_str.parse().unwrap();

    let parsed = parse_set_cookie(&raw_set_cookie);
    assert_eq!(parsed.name(), "id");
    assert!(!parsed.value().contains("alice"));
    assert!(!parsed.value().contains(real_id_str));

    let cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: fixed_app_key(21),
        previous: Vec::new(),
    });
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let unsealed = cipher
        .unseal("id", parsed.value(), now)
        .expect("native cipher must unseal real SessionPlugin cookie payload");
    assert!(!unsealed.reissue);
    assert_eq!(unsealed.payload.v, 1);
    assert_eq!(unsealed.payload.id, real_id);
    assert_eq!(unsealed.payload.data.get("counter"), Some(&json!(1)));
    assert_eq!(unsealed.payload.data.get("user"), Some(&json!("alice")));
    assert!(unsealed.payload.exp > unsealed.payload.created);

    // 错误密钥、换名（AAD 绑定）、篡改密文均拒绝
    let wrong_cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: fixed_app_key(99),
        previous: Vec::new(),
    });
    assert!(wrong_cipher.unseal("id", parsed.value(), now).is_none());
    assert!(cipher.unseal("other", parsed.value(), now).is_none());
    let tampered = tamper_cookie_pair(&cookie_pair(&raw_set_cookie));
    let tampered_val = tampered.split_once('=').unwrap().1;
    assert!(cipher.unseal("id", tampered_val, now).is_none());

    running.shutdown().await.unwrap();
}

/// 多密钥轮换（`previous_keys`）：signed、private 与无状态 cookie 后端重签后与新版纯 `cookie 0.18` 双向互认。
#[tokio::test]
async fn legacy_key_rotation_reissue_and_native_interop() {
    let old_app_key = fixed_app_key(31);
    let new_app_key = fixed_app_key(32);
    let old_native_key = derive_native_cookie_key(&old_app_key);
    let new_native_key = derive_native_cookie_key(&new_app_key);

    // 1. 存库模式（signed + private）轮换重签
    for (mode, private) in [("signed", false), ("private", true)] {
        let store = MemorySessionStore::new(16, 16);
        let mut before = boot_store_mode(&store, mode, 31, &[]).await;
        let first = before
            .http()
            .unwrap()
            .oneshot(request_to("/set", None))
            .await
            .unwrap();
        let old_pair = cookie_pair(&set_cookie_header(&first));
        let real_id = read_body(first).await.split_once('|').unwrap().1.to_owned();
        before.shutdown().await.unwrap();

        let mut rotated = boot_store_mode(&store, mode, 32, &[31]).await;
        let router = rotated.http().unwrap();
        let res = router
            .clone()
            .oneshot(request_to("/get", Some(&old_pair)))
            .await
            .unwrap();
        let fresh_pair = cookie_pair(&set_cookie_header(&res));
        assert_ne!(fresh_pair, old_pair, "{mode}");
        assert_eq!(read_body(res).await, format!("1|alice|{real_id}"), "{mode}");

        // 新版仅持 new_key 即可读出重签后的 Cookie
        assert_eq!(
            native_read_cookie(&new_native_key, private, &fresh_pair, "id").as_deref(),
            Some(real_id.as_str()),
            "{mode}"
        );
        assert_eq!(
            native_read_cookie(&old_native_key, private, &fresh_pair, "id"),
            None
        );

        // 反方向轮换：新版用 old_key 签发 -> 真实旧版轮换实例读出并重签为 new_key
        let native_old = cookie_pair(&native_issue_cookie(
            &old_native_key,
            private,
            "id",
            &real_id,
        ));
        let res = router
            .oneshot(request_to("/get", Some(&native_old)))
            .await
            .unwrap();
        let reissued_pair = cookie_pair(&set_cookie_header(&res));
        assert_eq!(read_body(res).await, format!("1|alice|{real_id}"), "{mode}");
        assert_eq!(
            native_read_cookie(&new_native_key, private, &reissued_pair, "id").as_deref(),
            Some(real_id.as_str()),
            "{mode}"
        );
        rotated.shutdown().await.unwrap();
    }

    // 2. 无状态 cookie 后端轮换重签
    let mut before = boot_stateless(31, &[]).await;
    let first = before
        .http()
        .unwrap()
        .oneshot(request_to("/set", None))
        .await
        .unwrap();
    let old_pair = cookie_pair(&set_cookie_header(&first));
    let real_id: Id = read_body(first)
        .await
        .split_once('|')
        .unwrap()
        .1
        .parse()
        .unwrap();
    before.shutdown().await.unwrap();

    let mut rotated = boot_stateless(32, &[31]).await;
    let res = rotated
        .http()
        .unwrap()
        .oneshot(request_to("/get", Some(&old_pair)))
        .await
        .unwrap();
    let fresh_header = set_cookie_header(&res);
    assert_eq!(read_body(res).await, format!("1|alice|{real_id}"));

    let new_only_cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: new_app_key,
        previous: Vec::new(),
    });
    let parsed = parse_set_cookie(&fresh_header);
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let unsealed = new_only_cipher
        .unseal("id", parsed.value(), now)
        .expect("new key alone must unseal reissued stateless cookie");
    assert!(!unsealed.reissue);
    assert_eq!(unsealed.payload.id, real_id);
    assert_eq!(unsealed.payload.data.get("user"), Some(&json!("alice")));
    rotated.shutdown().await.unwrap();
}

/// 反方向（新版纯 `cookie 0.18` 签发 -> 真实旧版 `SessionPlugin` 读）：验证混跑与回滚不掉登录。
#[tokio::test]
async fn native_cookie_issued_to_legacy_session_plugin_round_trip() {
    let app_key = fixed_app_key(41);
    let native_key = derive_native_cookie_key(&app_key);

    // 1. 存库模式（signed + private）
    for (mode, private) in [("signed", false), ("private", true)] {
        let store = MemorySessionStore::new(16, 16);
        let id = Id::default();
        let expiry = OffsetDateTime::now_utc() + time::Duration::hours(1);
        let mut data = HashMap::new();
        data.insert("counter".to_owned(), json!(7));
        data.insert("user".to_owned(), json!("bob"));
        let stored_record = Record {
            id: Id(0),
            data,
            expiry_date: expiry,
        };
        let stored = StoredRecord {
            bytes: serde_json::to_vec(&stored_record).unwrap(),
            expiry,
            class: SessionClass::Anonymous,
        };
        assert!(store.create(SessionKey::of(&id), &stored).await.unwrap());

        let native_pair = cookie_pair(&native_issue_cookie(
            &native_key,
            private,
            "id",
            &id.to_string(),
        ));
        let mut running = boot_store_mode(&store, mode, 41, &[]).await;
        let res = running
            .http()
            .unwrap()
            .oneshot(request_to("/get", Some(&native_pair)))
            .await
            .unwrap();
        assert_eq!(read_body(res).await, format!("7|bob|{id}"), "{mode}");
        running.shutdown().await.unwrap();
    }

    // 2. 无状态 cookie 后端
    let cipher = CookieSessionCipher::new(CookieSessionKeys {
        current: app_key,
        previous: Vec::new(),
    });
    let id = Id::default();
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let mut data = HashMap::new();
    data.insert("counter".to_owned(), json!(9));
    data.insert("user".to_owned(), json!("carol"));
    let payload = CookiePayload::new(id, now + 3_600, now, data);
    let token = cipher.seal("id", &payload, 2_048).unwrap();
    let req_cookie = format!("id={token}");

    let mut running = boot_stateless(41, &[]).await;
    let res = running
        .http()
        .unwrap()
        .oneshot(request_to("/get", Some(&req_cookie)))
        .await
        .unwrap();
    assert_eq!(read_body(res).await, format!("9|carol|{id}"));
    running.shutdown().await.unwrap();
}
