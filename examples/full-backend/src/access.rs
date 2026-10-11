//! 推送、广播、Task 与 WebSocket uid 绑定只接受部署密钥 `auth.jwt.secret` 签发的 HS256 JWT。
//! 其余校验规则写成最高优先级 override：只挂载部分文件的配置目录也无法关闭保护。

use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::axum::extract::FromRequestParts;
use kxed::axum::http::request::Parts;
use kxed::config::{ConfigError, ConfigRepository};
use kxed::identity::Identity;
use kxed::plugins::auth::AuthPlugin;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::net::SocketAddr;

pub(super) const ISSUER: &str = "kxed-full-backend";
pub(super) const AUDIENCE: &str = "kxed-full-backend";
pub(super) const ROLE_CLAIM: &str = "role";
pub(super) const OPERATOR_ROLE: &str = "operator";
/// 未列出的路由按 `auth.default_policy = "required"` 要求 JWT，新增路由默认受保护。
const PUBLIC_PATHS: [&str; 2] = ["/plugins", super::openapi::PATH];

/// 缺 `auth.jwt.secret`（环境变量 `KXED__AUTH__JWT__SECRET`）时 AuthPlugin 在预检与启动时拒绝。
pub(super) fn require_auth(mut loader: ConfigLoader) -> Result<ConfigLoader, ConfigError> {
    let overrides: [(&str, Value); 6] = [
        ("auth.default_policy", json!("required")),
        ("auth.anonymous_paths", json!(PUBLIC_PATHS)),
        ("auth.jwt.enabled", json!(true)),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([AUDIENCE])),
        (
            "auth.jwt.metadata_claims",
            json!([{ "name": ROLE_CLAIM, "claim": ROLE_CLAIM, "required": false }]),
        ),
    ];
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    Ok(loader)
}

/// local overlay 的 JWT 与 cookie 密钥公开在仓库里，任何人都能用它们伪造身份，只允许绑在回环地址上。
pub(super) fn local_keys_on_loopback(repository: &ConfigRepository) -> Result<(), ConfigError> {
    if repository.environment() != "local" {
        return Ok(());
    }
    let bind: String = repository.get("server.http.bind")?;
    if bind
        .parse::<SocketAddr>()
        .is_ok_and(|address| address.ip().is_loopback())
    {
        return Ok(());
    }
    Err(ConfigError::section(
        "auth",
        "the local environment carries the repository's public demo keys; bind server.http.bind to loopback or select KXED_ENV=production with injected keys",
    ))
}

pub(super) fn install(app: App) -> App {
    app.plugin(AuthPlugin::new().with_access(ClaimRoles))
        .config_rule(|config| Ok(local_keys_on_loopback(config)?))
}

/// JWT 已由部署密钥签名，`role` claim 直接作为角色，不查库。
struct ClaimRoles;

impl GuardAccess for ClaimRoles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        Ok(Grants::roles_only(identity.metadata(ROLE_CLAIM))?)
    }
}

/// 推送、广播和 Task 入口要求 `operator` 角色，缺少时 403 `forbidden`；普通用户 token 只能绑定自己的 uid。
/// 写成提取器放在参数首位，请求体解析之前就拒绝。
pub(super) struct Operator;

impl<S: Send + Sync> FromRequestParts<S> for Operator {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, AppErr> {
        let ctx = AppCtx::from_request_parts(parts, state).await?;
        ctx.require_role(OPERATOR_ROLE).await?;
        Ok(Self)
    }
}
