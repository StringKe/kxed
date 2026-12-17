//! `fuzz/` 的入口：只转调认证层的 `Authorization: Bearer` 提取、JWT 校验与 SQL 存储记录解码，不变式由 fuzz target 断言。

use crate::auth::jwt::JwtVerifier;
use crate::auth::layer::{bearer_token, Rejection};
use crate::auth::{AuthConfig, AuthKind, AuthPrincipal, AuthSessionInfo, StoredAuthSession};
use axum::extract::Request;
use axum::http::HeaderMap;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use kxed_core::audit::ActorIdKind;
use kxed_core::ConfigSection;
use serde_json::{json, Value};
use std::sync::LazyLock;

const JWT_SECRET: [u8; 32] = [7; 32];
const JWT_ISSUER: &str = "https://issuer.example";
const JWT_AUDIENCE: &str = "kxed-api";
const JWT_LEEWAY_SECS: f64 = 60.0;

/// 固定 HS256 密钥、issuer、audience 与 `tenant` claim 的校验器，其余取 `auth.jwt` 的缺省值。
static JWT: LazyLock<JwtVerifier> = LazyLock::new(|| {
    let mut config = AuthConfig::defaults();
    config["jwt"]["enabled"] = json!(true);
    config["jwt"]["issuers"] = json!([JWT_ISSUER]);
    config["jwt"]["audiences"] = json!([JWT_AUDIENCE]);
    config["jwt"]["tenant_claim"] = json!("tenant");
    config["jwt"]["secret"] = json!(STANDARD.encode(JWT_SECRET));
    let config: AuthConfig = serde_json::from_value(config).expect("fuzz auth config");
    let verifier = JwtVerifier::compile(&config, ActorIdKind::Varchar(64));
    verifier.ok().flatten().expect("fuzz JWT verifier")
});

/// `Ok(None)` 是没有本层凭据；`Err` 给出拒绝类别。
pub fn bearer(headers: &HeaderMap, max_bytes: usize) -> Result<Option<String>, &'static str> {
    let mut request = Request::new(axum::body::Body::empty());
    *request.headers_mut() = headers.clone();
    bearer_token(&request, max_bytes)
        .map(|token| token.map(str::to_string))
        .map_err(|rejection| match rejection {
            Rejection::BadRequest => "bad_request",
            Rejection::Unauthorized => "unauthorized",
            Rejection::Conflict => "conflict",
            Rejection::Unavailable => "unavailable",
        })
}

/// 先断言未签名输入原样作为 Bearer 令牌必被拒绝，再以固定密钥签名作为 claims 段校验；接受时核对 `sub`、`tenant`、`iss`、`aud`、`exp` 与 `nbf` 不变式。
pub fn jwt_claims(data: &[u8]) -> bool {
    if let Ok(token) = std::str::from_utf8(data) {
        assert!(
            JWT.authenticate(token).is_err(),
            "an unsigned token was accepted"
        );
    }
    let Ok(identity) = JWT.authenticate(&signed(data)) else {
        return false;
    };
    let claims: Value = serde_json::from_slice(data).expect("accepted claims are JSON");
    assert_eq!(claims["sub"].as_str(), Some(identity.subject()));
    assert_eq!(identity.tenant(), claims["tenant"].as_str());
    assert_eq!(claims["iss"].as_str(), Some(JWT_ISSUER));
    let audience = &claims["aud"];
    assert!(
        audience.as_str() == Some(JWT_AUDIENCE)
            || audience
                .as_array()
                .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(JWT_AUDIENCE))),
        "{audience}"
    );
    let now = kxed_core::clock::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    let exp = claims["exp"]
        .as_f64()
        .expect("an accepted JWT carries a numeric exp");
    assert!(exp + JWT_LEEWAY_SECS + 1.0 >= now, "expired at {exp}");
    if let Some(nbf) = claims.get("nbf").and_then(Value::as_f64) {
        assert!(nbf - JWT_LEEWAY_SECS - 1.0 <= now, "not before {nbf}");
    }
    true
}

fn signed(claims: &[u8]) -> String {
    let header = URL_SAFE_NO_PAD.encode(br#"{"alg":"HS256","typ":"JWT"}"#);
    let message = format!("{header}.{}", URL_SAFE_NO_PAD.encode(claims));
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &JWT_SECRET);
    let signature = ring::hmac::sign(&key, message.as_bytes());
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature.as_ref()))
}

/// 输入按第一个 0 字节分成行 id 与 `body` 列。解开的记录与行一致，组身份与判活不 panic，再编码一次解回同一份记录。
pub fn stored_session(data: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(data) else {
        return false;
    };
    let (id, body) = text.split_once('\0').unwrap_or(("", text));
    let Ok(record) = StoredAuthSession::decode_body(body, id) else {
        return false;
    };
    assert_eq!(record.info.id, id);
    assert_eq!(record.info.subject, record.principal.subject);
    assert_eq!(record.info.tenant, record.principal.tenant);
    let _ = record.identity();
    for now in [i64::MIN, 0, record.info.expires_at, i64::MAX] {
        let _ = record.is_active(now);
    }
    let again = serde_json::to_string(&record).expect("a decoded record encodes");
    if again.len() <= 32_768 {
        let decoded = StoredAuthSession::decode_body(&again, id).expect("re-encoded record");
        assert_eq!(decoded.info, record.info);
        assert_eq!(decoded.principal.subject, record.principal.subject);
        assert_eq!(decoded.cookie_id, record.cookie_id);
    }
    true
}

pub fn jwt_seeds() -> Vec<Vec<u8>> {
    let far = 4_102_444_800_u64;
    [
        json!({ "sub": "alice", "iss": JWT_ISSUER, "aud": JWT_AUDIENCE, "exp": far }),
        json!({ "sub": "7", "tenant": "acme", "iss": JWT_ISSUER, "aud": ["other", JWT_AUDIENCE], "exp": far, "nbf": 0, "jti": "device-1" }),
        json!({ "sub": "", "iss": JWT_ISSUER, "aud": JWT_AUDIENCE, "exp": far }),
        json!({ "sub": "alice", "iss": JWT_ISSUER, "aud": JWT_AUDIENCE, "exp": 1 }),
        json!({ "sub": "alice", "tenant": 7, "iss": "https://elsewhere.example", "aud": JWT_AUDIENCE }),
    ]
    .iter()
    .map(|claims| serde_json::to_vec(claims).expect("seed claims"))
    .collect()
}

pub fn stored_session_seeds() -> Vec<Vec<u8>> {
    let info = |id: &str, tenant: Option<&str>| AuthSessionInfo {
        id: id.to_owned(),
        guard: kxed_core::GuardName::new("user").expect("guard"),
        subject: "42".to_owned(),
        tenant: tenant.map(str::to_owned),
        kind: AuthKind::Session,
        device: "laptop".to_owned(),
        abilities: vec!["*".to_owned()],
        created_at: 1_700_000_000,
        created_at_ms: 0,
        expires_at: 1_700_086_400,
        last_seen_at: 1_700_000_600,
        idle_secs: 1_800,
        remember: false,
        impersonator: None,
        ip: Some("192.0.2.10".parse().expect("ip")),
        user_agent: Some("Mozilla/5.0".to_owned()),
        amr: Vec::new(),
    };
    let mut principal = AuthPrincipal::new("42")
        .with_tenant("acme")
        .with_security_stamp("stamp");
    let session = StoredAuthSession {
        info: info("s1", Some("acme")),
        principal: principal.clone(),
        token_hash: Some("ab".repeat(32)),
        cookie_id: None,
    };
    principal.tenant = None;
    let mismatched = StoredAuthSession {
        info: info("s2", Some("acme")),
        principal,
        token_hash: None,
        cookie_id: Some("cd".repeat(32)),
    };
    let encode = |id: &str, record: &StoredAuthSession| {
        [
            id.as_bytes(),
            b"\0",
            serde_json::to_string(record)
                .expect("seed record")
                .as_bytes(),
        ]
        .concat()
    };
    vec![
        encode("s1", &session),
        encode("other", &session),
        encode("s2", &mismatched),
        b"s3\0{\"info\":{}}".to_vec(),
    ]
}
