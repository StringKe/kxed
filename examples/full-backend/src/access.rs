//! 推送、广播、Task 与 WebSocket uid 绑定只接受部署密钥 `auth.jwt.secret` 签发的 HS256 JWT。
//! 其余校验规则写成最高优先级 override：只挂载部分文件的配置目录也无法关闭保护。

use kxed::axum::extract::FromRequestParts;
use kxed::axum::http::request::Parts;
use kxed::config::{ConfigError, ConfigRepository};
use kxed::http::RequestContext;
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

/// 经 `App::provide_with` 登记：存在即表示 local 环境的公开演示密钥只绑在回环地址上。
pub(super) struct LocalKeysOnLoopback;

/// local overlay 的 JWT 与 cookie 密钥公开在仓库里，任何人都能用它们伪造身份，只允许绑在回环地址上。
pub(super) fn local_keys_on_loopback(
    repository: &ConfigRepository,
) -> Result<LocalKeysOnLoopback, ConfigError> {
    if repository.environment() != "local" {
        return Ok(LocalKeysOnLoopback);
    }
    let bind: String = repository.get("server.http.bind")?;
    if bind
        .parse::<SocketAddr>()
        .is_ok_and(|address| address.ip().is_loopback())
    {
        return Ok(LocalKeysOnLoopback);
    }
    Err(ConfigError::section(
        "auth",
        "the local environment carries the repository's public demo keys; bind server.http.bind to loopback or select KXED_ENV=production with injected keys",
    ))
}

pub(super) fn install(app: App) -> App {
    app.plugin(AuthPlugin::new())
        .provide_with(|config| Ok(local_keys_on_loopback(config)?))
}

/// 推送、广播和 Task 入口只接受带 `role=operator` claim 的身份；普通用户 token 只能绑定自己的 uid。
pub(super) struct Operator;

impl<S: Send + Sync> FromRequestParts<S> for Operator {
    type Rejection = AppErr;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, AppErr> {
        let identity = parts
            .extensions
            .get::<RequestContext>()
            .and_then(RequestContext::identity);
        match identity {
            None => Err(AppErr::unauthorized()),
            Some(identity) if identity.metadata(ROLE_CLAIM) == Some(OPERATOR_ROLE) => Ok(Self),
            Some(_) => Err(AppErr::new(StatusCode::FORBIDDEN, "operator role required")),
        }
    }
}
