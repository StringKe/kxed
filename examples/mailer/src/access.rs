//! 回执只发给已认证用户自己的邮箱：收件地址取自 JWT 的 `email` claim，请求体无法指定收件人。

use kxed::config::SecretString;
use kxed::plugins::auth::install_crypto_provider;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed::plugins::auth::AuthConfig;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const ISSUER: &str = "kxed-mailer";
pub(crate) const AUDIENCE: &str = "kxed-mailer";
pub(crate) const EMAIL_CLAIM: &str = "email";
const TOKEN_LIFETIME_SECS: u64 = 600;

/// 以最高优先级写入，配置文件与环境变量都关不掉认证；`email` claim 必填，缺它的 token 在认证层就被拒。
/// 签名密钥是 `auth.jwt.secret`（环境变量 `KXED__AUTH__JWT__SECRET`），缺它时启动失败。
pub(crate) fn require_auth(mut loader: ConfigLoader) -> kxed::Result<ConfigLoader> {
    let overrides: [(&str, Value); 5] = [
        ("auth.default_policy", json!("required")),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
        (
            "auth.jwt.metadata_claims",
            json!([{ "name": EMAIL_CLAIM, "claim": EMAIL_CLAIM, "required": true }]),
        ),
    ];
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    Ok(loader)
}

/// `token` 命令不启动 App，从同一组配置来源读出校验用的密钥来签发；缺密钥时 section 校验已经报错。
pub(crate) fn jwt_secret(loader: ConfigLoader) -> kxed::Result<SecretString> {
    let auth = require_auth(loader)?.load()?.section::<AuthConfig>()?;
    Ok(auth
        .jwt
        .secret
        .clone()
        .ok_or("auth.jwt.secret is not set")?)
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
pub(crate) fn sign(secret_base64: &str, subject: &str, email: &str) -> Result<String, String> {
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
    let key = EncodingKey::from_base64_secret(secret_base64).map_err(|error| error.to_string())?;
    encode(&Header::new(Algorithm::HS256), &claims, &key).map_err(|error| error.to_string())
}
