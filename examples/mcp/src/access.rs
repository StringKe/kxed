//! `/mcp` 与业务路由同在 Auth 层之后：只接受 `auth.jwt.secret` 签发的 HS256 JWT，subject 是下单人。

use kxed::config::SecretString;
use kxed::plugins::auth::install_crypto_provider;
use kxed::plugins::auth::jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use kxed::plugins::auth::AuthConfig;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};

const ISSUER: &str = "kxed-mcp";
const AUDIENCE: &str = "kxed-mcp";
const TOKEN_LIFETIME_SECS: u64 = 600;

/// 以最高优先级写入，配置文件与环境变量都关不掉认证；缺 `auth.jwt.secret`（`KXED__AUTH__JWT__SECRET`）时启动失败。
pub(crate) fn require_auth(mut loader: ConfigLoader) -> kxed::Result<ConfigLoader> {
    let overrides: [(&str, Value); 4] = [
        ("auth.default_policy", json!("required")),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
    ];
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    Ok(loader)
}

/// 用服务进程校验 token 的同一把密钥，签发 10 分钟有效的本机演示 token。
///
/// 离线命令：只读配置，不启动 plugin。生产环境由账户服务签发 token。
#[derive(Command)]
#[command(name = "token issue", offline)]
pub(crate) struct IssueToken {
    /// JWT subject，即下单人 id
    subject: String,
}

impl Command for IssueToken {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let auth = ctx.config::<AuthConfig>()?;
        let secret: &SecretString = auth
            .jwt
            .secret
            .as_ref()
            .ok_or_else(|| AppErr::internal("auth.jwt.secret is not set"))?;
        let token = sign(secret.expose_secret(), &self.subject)?;
        Ok(Output::text(token))
    }
}

pub(crate) fn sign(secret_base64: &str, subject: &str) -> Result<String, String> {
    install_crypto_provider();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| error.to_string())?;
    let claims = json!({
        "iss": ISSUER,
        "aud": AUDIENCE,
        "sub": subject,
        "exp": now.as_secs() + TOKEN_LIFETIME_SECS,
    });
    let key = EncodingKey::from_base64_secret(secret_base64).map_err(|error| error.to_string())?;
    encode(&Header::new(Algorithm::HS256), &claims, &key).map_err(|error| error.to_string())
}
