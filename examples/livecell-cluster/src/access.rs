//! 登录用户来自 Bearer JWT：各进程用同一把 `auth.jwt.secret` 验签，不需要全集群共享的 token 或 session 存储。
//! 页面与门禁路由都对匿名开放，带 JWT 的请求才是 guard `user` 下的登录用户，按收件人的会话通知只写进这类页面。

use kxed::config::ConfigError;
use kxed::plugins::auth::AuthPlugin;
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

/// JWT 的 `iss` 与 `aud` 都取这个值。
pub const ISSUER: &str = "kxed-livecell-cluster";

/// 以最高优先级写入，配置文件改不掉匿名放行与 issuer；JWT 由部署设 `auth.jwt.enabled` 与 `auth.jwt.secret` 打开。
pub fn loader() -> Result<ConfigLoader, ConfigError> {
    let overrides: [(&str, Value); 3] = [
        ("auth.default_policy", json!("anonymous")),
        ("auth.jwt.issuers", json!([ISSUER])),
        ("auth.jwt.audiences", json!([ISSUER])),
    ];
    let mut loader = ConfigLoader::new();
    for (path, value) in overrides {
        loader = loader.with_override(path, value)?;
    }
    Ok(loader)
}

pub fn install(app: App) -> App {
    app.plugin(AuthPlugin::new())
}
