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

/// 用服务进程校验 token 的同一把密钥，签发 10 分钟有效的本机演示 token。
///
/// 离线命令：只读配置，不启动 plugin、不连 SMTP。生产环境由账户服务签发 token。
#[derive(Command)]
#[command(name = "token", offline)]
pub(crate) struct IssueToken {
    /// JWT subject，即用户 id
    subject: String,
    /// 写进 `email` claim 的收件地址
    email: String,
}

impl Command for IssueToken {
    async fn run(self, ctx: AppCtx) -> Result<Output, AppErr> {
        let failed = |message: String| AppErr::new(StatusCode::INTERNAL_SERVER_ERROR, message);
        let auth = ctx
            .config::<AuthConfig>()
            .map_err(|error| failed(error.to_string()))?;
        let secret: &SecretString = auth
            .jwt
            .secret
            .as_ref()
            .ok_or_else(|| failed("auth.jwt.secret is not set".to_owned()))?;
        let token = sign(secret.expose_secret(), &self.subject, &self.email).map_err(failed)?;
        Ok(Output::text(token))
    }
}

/// 收件人是请求者本人：返回 JWT subject 与它的 `email` claim。
pub(crate) async fn requester(ctx: &AppCtx) -> Result<(String, String), AppErr> {
    let identity = ctx.require_identity().await?;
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
