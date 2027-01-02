# 认证

签发并撤销 Bearer 令牌，限制报表访问，并为敏感操作增加二次密码确认。

## 配置登录保护范围与接口限流

新建 `Cargo.toml`。

```toml
[package]
name = "guide-auth"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["auth", "security"] }
```

新建 `config/auth.toml`，允许匿名登录。`/me` 下的请求必须携带有效凭据。

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

新建 `config/security.toml`，把同一来源的登录频率限制在每分钟 5 次。

```toml
[[rate_limit.routes]]
path_prefix = "/login"
requests_per_minute = 5
burst = 5
```

## 编写登录、登出与二次密码确认

找不到账号时也要调用 `verify_and_upgrade`，统一返回 `401`。演示中只有 `alice` 能读报表。

新建 `src/auth.rs`。

```rust
use kxed::config::SecretString;
use kxed::plugins::auth::{AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession};
use kxed::prelude::*;

struct Account {
    id: &'static str,
    name: &'static str,
    password_hash: &'static str,
}

const PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw";
const ACCOUNTS: [Account; 2] = [
    Account { id: "1", name: "alice", password_hash: PASSWORD_HASH },
    Account { id: "2", name: "bob", password_hash: PASSWORD_HASH },
];

pub(crate) struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn is_valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS.iter().any(|account| account.id == session.principal.subject))
    }
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: SecretString,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let account = ACCOUNTS.iter().find(|account| account.name == login.name);
    let hash = account.map(|account| account.password_hash.to_owned());
    let check = ctx.password_verifier()?.verify_and_upgrade(login.password, hash).await?;
    let Some(account) = account.filter(|_| check.is_valid()) else {
        return Err(rejected());
    };
    let issued = ctx.auth_sessions()?.issue_token(AuthPrincipal::new(account.id), LoginOptions::default()).await?;
    Ok(issued.token.expose_secret().to_owned())
}

pub(crate) async fn reports(ctx: AppCtx) -> Result<String, AppErr> {
    if ctx.require_identity().await?.subject() != "1" {
        return Err(AppErr::forbidden());
    }
    Ok("reports\n".to_owned())
}

pub(crate) async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(format!("{}\n", identity.subject()))
}

pub(crate) async fn logout(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.auth_sessions()?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn rejected() -> AppErr {
    AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials").with_code("invalid_credentials")
}

#[derive(Deserialize)]
pub(crate) struct Password {
    password: SecretString,
}

pub(crate) async fn confirm_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    let account = ACCOUNTS.iter().find(|account| account.id == identity.subject()).ok_or_else(AppErr::unauthorized)?;
    ctx.recent_auth()?.confirm(&identity, form.password, account.password_hash.to_owned()).await
}

pub(crate) async fn check_export() -> Result<StatusCode, AppErr> {
    Ok(StatusCode::NO_CONTENT)
}
```

新建 `src/main.rs`，给导出预检接口挂上 `require_recent_auth`，只接受 15 分钟内的确认凭据。

```rust
mod auth;

use kxed::plugins::auth::{require_recent_auth, AuthPlugin, MemoryAuthStore};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use std::time::Duration;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(1024)?, auth::Accounts))
        .routes(|router| {
            router
                .route("/login", post(auth::login))
                .route("/me", get(auth::me))
                .route("/me/logout", post(auth::logout))
                .route("/me/reports", get(auth::reports))
                .route("/me/confirm-password", post(auth::confirm_password))
                .route(
                    "/me/export-check",
                    post(auth::check_export).layer(require_recent_auth(Duration::from_secs(900))),
                );
        })
        .run()
        .await
}
```

注册和登录还应按来源限制尝试次数，见[来源与限流](../../crates/plugins/docs/HTTP-SECURITY.md#来源-key-与限流)。

## 验证

在新工程中生成 `app.key`，用于签发二次确认凭据。不要覆盖已有项目的密钥。

```bash exec
printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > config/app.toml
```

```bash run
cargo run
```

另开终端，先登录并注销，再比较两个演示账号的报表权限。最后用 `alice` 验证导出预检。密码确认凭据仅在签发时的登录会话中有效。

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"name":"alice","password":"wrong"}' http://127.0.0.1:8080/login
TOKEN=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me/logout
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
BOB=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"bob","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $BOB" http://127.0.0.1:8080/me/reports
ALICE=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/me/reports
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $ALICE" http://127.0.0.1:8080/me/export-check
CONFIRM=$(curl --fail --silent -H "authorization: Bearer $ALICE" -H 'content-type: application/json' -d '{"password":"correct horse battery"}' http://127.0.0.1:8080/me/confirm-password)
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $ALICE" -H "x-password-confirmation: $CONFIRM" http://127.0.0.1:8080/me/export-check
```

预期输出如下。

```text output
401
401
1
204
401
403
reports
403
204
```

注销后，旧令牌再访问 `/me` 返回 `401`。`bob` 已登录，但无权查看报表，返回 `403`。`alice` 访问同一接口返回 `reports`。

最后两行对应导出预检。`alice` 已能查看报表，直接请求导出仍得到 `403`。在同一会话中完成二次确认后，请求返回 `204`。会话绑定和有效期的边界见[二次确认测试](../../crates/plugins/src/auth/tests/recent_auth.rs)。

## 账户与会话存储

`MemoryAuthStore` 重启后会清空会话。要共享会话，用 `AuthPlugin::with_database` 或 `with_redis`，再为业务账户实现 `AuthSessionValidator`。注册接口见[账户注册与登录](08-accounts.md)。

## 确认密码与两步验证设置

缺少有效的 `x-password-confirmation` 时，受保护路由返回 `403`。二次确认只检查当前密码。若要在登录时再校验动态口令，需接入 `TwoFactorLogin` 和业务账户存储，见[认证插件](../../crates/plugins/docs/AUTH.md)。

使用 `IdentityRoutes` 时，用户用恢复码登录后，仍需打开验证器，输入新的 6 位动态码才能[重新生成恢复码](../../crates/plugins/docs/IDENTITY.md#重新生成恢复码)。挂载 `IdentityPlugin` 标准路由时，删号、签发 API key、改已有 PIN、开启两步验证与登记 Passkey 均要求先通过 `/recent-auth/confirm` 完成近期验证；第三方登录与 Passkey 须显式注册 `with_oauth_verifier` / `with_passkey_verifier` 后才会挂载端点，见[统一身份底座](../../crates/plugins/docs/IDENTITY.md)。

## 角色与权限

演示账号固定，直接核对用户 ID。要集中管理角色和权限，给 Procedure 声明 `permission`，并用 `AuthPlugin` 注册授权策略，见[双节点作业示例](../../examples/procedure-cluster/src/main.rs)。若要在启动和 `config check` 阶段强制检查每条 HTTP 路由都声明了 `.public(..)` 或 `.action(..)`，在 `App::routes` 顶层调用 `router.require_route_auth_decls()`，见[声明授权意图](../reference/HTTP.md#声明授权意图)。

## 对象级授权

登录只确认主体。要核对权限，准备两个用户和分别属于两人的记录。用户甲查列表、点开详情、按 ID 提交时，都只应访问自己的记录。拒绝后还要确认目标数据没有变化。

检查单条记录时，要同时核对调用者和记录归属。列表也要先过滤、再分页。参见[报表查询](../../examples/full-backend/src/reports.rs)，普通用户读取他人的报表时收到 `404`。


如果目录放在内存里，可以用 `FilterPlan` 对记录求值。总数和分页都应基于过滤后的结果。跨站岗位需要按站点成对授权，见[同一员工在不同站点的权限](../concepts/AUTHZ-MULTI-SITE-MANIFEST.md)。
