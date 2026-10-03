use kxed::plugins::auth::jsonwebtoken::{
    encode, get_current_timestamp, Algorithm, EncodingKey, Header,
};
use kxed::plugins::auth::{AuthFuture, AuthSessionValidator, StoredAuthSession};
use kxed::serde::Serialize;
use kxed::serde_json::{json, Value};

/// 压测身份没有账户表，账户总是有效；每次认证仍调用一次，开销计入测量。
pub struct Accounts;

impl AuthSessionValidator for Accounts {
    fn valid<'a>(&'a self, _: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }
}

/// 与 `framework::plugins` 使用同一组 HS256 测试密钥，避免额外引入未经验证的密钥材料。
const JWT_KEY_BASE64: &str =
    "MDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYwMTIzNDU2Nzg5YWJjZGVmMDEyMzQ1Njc4OWFiY2RlZg==";
const JWT_KEY: &[u8] = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const ISSUER: &str = "https://issuer.example";
const AUDIENCE: &str = "kxed-bench";
pub const SUBJECT: &str = "1001";

#[derive(Serialize)]
#[serde(crate = "kxed::serde")]
struct Claims<'a> {
    sub: &'a str,
    iss: &'a str,
    aud: &'a str,
    exp: u64,
}

/// `/capacity` 必须认证，且只允许 `SUBJECT` 的 GET；`jwt` 为 true 时同时接受 HS256 bearer。
pub fn overrides(jwt: bool) -> Vec<(&'static str, Value)> {
    let mut overrides = vec![
        ("auth.default_policy", json!("required")),
        ("authorization.protected_paths", json!(["/capacity"])),
        (
            "authorization.policies",
            json!([{
                "principal": { "kind": "identity", "name": SUBJECT },
                "domain": "*",
                "object": "/capacity",
                "action": "GET",
                "effect": "allow"
            }]),
        ),
    ];
    if jwt {
        overrides.extend([
            ("auth.jwt.enabled", json!(true)),
            ("auth.jwt.issuers", json!([ISSUER])),
            ("auth.jwt.audiences", json!([AUDIENCE])),
            (
                "auth.jwt.keys",
                json!([{
                    "kid": "bench",
                    "algorithm": "HS256",
                    "material": { "format": "hmac_base64", "value": JWT_KEY_BASE64 }
                }]),
            ),
        ]);
    }
    overrides
}

pub fn bearer_capacity_request() -> Result<Vec<u8>, String> {
    let mut header = Header::new(Algorithm::HS256);
    header.kid = Some("bench".into());
    let token = encode(
        &header,
        &Claims {
            sub: SUBJECT,
            iss: ISSUER,
            aud: AUDIENCE,
            exp: get_current_timestamp() + 300,
        },
        &EncodingKey::from_secret(JWT_KEY),
    )
    .map_err(|error| error.to_string())?;
    Ok(format!("GET /capacity HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: keep-alive\r\nAuthorization: Bearer {token}\r\n\r\n").into_bytes())
}
