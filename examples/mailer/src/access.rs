//! 回执只发给已认证用户自己的邮箱：收件地址取自 JWT 的 `email` claim，请求体无法指定收件人。

use kxed::plugins::auth::install_crypto_provider;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use kxed::{ConfigError, SecretString};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const ISSUER: &str = "kxed-mailer";
pub(crate) const AUDIENCE: &str = "kxed-mailer";
pub(crate) const EMAIL_CLAIM: &str = "email";
const TOKEN_LIFETIME_SECS: u64 = 600;

/// `access.jwt_key_base64`（环境变量 `KXED__ACCESS__JWT_KEY_BASE64`）：校验 token 的 HS256 密钥。
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct AccessConfig {
    jwt_key_base64: SecretString,
}

kxed::config_section!(AccessConfig);

impl ConfigSection for AccessConfig {
    const NAMESPACE: &'static str = "access";

    fn validate(&self) -> Result<(), ConfigError> {
        if self.jwt_key_base64.expose_secret().is_empty() {
            return Err(ConfigError::Section {
                namespace: Self::NAMESPACE,
                message: "jwt_key_base64 must not be empty".to_owned(),
            });
        }
        Ok(())
    }
}

/// 签名密钥要在写入认证 override 之前取出，所以单独加载一次。
pub(crate) fn jwt_key(loader: ConfigLoader) -> kxed::Result<String> {
    let access = loader.load()?.section::<AccessConfig>()?;
    Ok(access.jwt_key_base64.expose_secret().to_owned())
}

/// 以最高优先级写入，配置文件与环境变量都关不掉认证；`email` claim 必填，缺它的 token 在认证层就被拒。
pub(crate) fn overrides(key_base64: &str) -> [(&'static str, Value); 6] {
    [
        ("auth.default_policy", json!("required")),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
        (
            "auth.jwt.metadata_claims",
            json!([{ "name": EMAIL_CLAIM, "claim": EMAIL_CLAIM, "required": true }]),
        ),
        (
            "auth.jwt.keys",
            json!([{ "algorithm": "HS256", "material": { "format": "hmac_base64", "value": key_base64 } }]),
        ),
    ]
}

/// 收件人是请求者本人：返回 JWT subject 与它的 `email` claim。
pub(crate) fn requester(ctx: &AppCtx) -> Result<(String, String), AppErr> {
    let identity = ctx.identity().ok_or_else(AppErr::unauthorized)?;
    let email = identity
        .metadata(EMAIL_CLAIM)
        .ok_or_else(AppErr::unauthorized)?;
    Ok((identity.subject().to_owned(), email.to_owned()))
}

/// 本机开发用的签发入口；生产环境由账户服务签发 token，签名密钥只由签发方与本应用持有。
pub(crate) fn sign(key_base64: &str, subject: &str, email: &str) -> Result<String, String> {
    install_crypto_provider();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?;
    let mut claims = json!({
        "iss": ISSUER,
        "aud": AUDIENCE,
        "sub": subject,
        "exp": now.as_secs() + TOKEN_LIFETIME_SECS,
    });
    claims[EMAIL_CLAIM] = email.into();
    let key = EncodingKey::from_base64_secret(key_base64).map_err(|error| error.to_string())?;
    encode(&Header::new(Algorithm::HS256), &claims, &key).map_err(|error| error.to_string())
}
