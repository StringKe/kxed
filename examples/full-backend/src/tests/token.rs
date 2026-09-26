use crate::access::{AUDIENCE, ISSUER, OPERATOR_ROLE, ROLE_CLAIM};
use crate::resources;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn operator() -> String {
    sign("1", Some(OPERATOR_ROLE))
}

pub(super) fn user(subject: &str) -> String {
    sign(subject, None)
}

/// 用 local overlay 里的演示密钥签名，与进程校验使用同一份配置。
fn sign(subject: &str, role: Option<&str>) -> String {
    let repository = resources::config_loader()
        .environment("local")
        .unwrap()
        .read_dotenv(false)
        .read_process_environment(false)
        .load()
        .unwrap();
    let key = repository.get::<String>("access.jwt_key_base64").unwrap();
    let expires = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 600;
    let mut claims =
        kxed::serde_json::json!({ "iss": ISSUER, "aud": AUDIENCE, "sub": subject, "exp": expires });
    if let Some(role) = role {
        claims[ROLE_CLAIM] = role.into();
    }
    encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_base64_secret(&key).unwrap(),
    )
    .unwrap()
}
