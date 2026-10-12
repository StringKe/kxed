# 认证：登录与受保护路由

本篇加一个登录入口：用户名和密码校验通过后签发可撤销的 token，`/me` 只接受带这个 token 的请求，`/me/logout` 撤销它，`/me/reports` 只给 admin 角色。

## 写代码

新建 `Cargo.toml`，`features` 打开 `auth` 与 `security`：

```toml
[package]
name = "guide-auth"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["auth", "security"] }
```

`auth.default_policy` 默认是 `required`：没有列进 `auth.anonymous_paths` 的路径都要求身份。本篇改成默认匿名，只把 `/me` 开头的路径列为必须登录。

新建 `config/auth.toml`：

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

登录入口要限制猜密码的速度。`SecurityPlugin` 在认证之前按来源地址计数，`rate_limit.routes` 给 `/login` 单独加一档：每个来源每分钟补 5 次、最多连续 5 次，超出返回 429。速率也可以写 `requests_per_second` 或 `requests_per_hour`，每档只写其中一个。

新建 `config/security.toml`：

```toml
[[rate_limit.routes]]
path_prefix = "/login"
requests_per_minute = 5
burst = 5
```

新建 `src/auth.rs`：

```rust
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::config::SecretString;
use kxed::identity::Identity;
use kxed::plugins::auth::{
    AuthError, AuthPrincipal, AuthSessionValidator, AuthSessions, LoginOptions,
    PasswordVerifier, StoredAuthSession,
};
use kxed::prelude::*;
use std::sync::Arc;

struct Account {
    id: &'static str,
    name: &'static str,
    password_hash: &'static str,
}

/// 两个演示账户的密码都是 `correct horse battery`。真实应用把账户与 Argon2id 哈希存在数据库里。
const PASSWORD_HASH: &str = "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw";

const ACCOUNTS: [Account; 2] = [
    Account {
        id: "1",
        name: "alice",
        password_hash: PASSWORD_HASH,
    },
    Account {
        id: "2",
        name: "bob",
        password_hash: PASSWORD_HASH,
    },
];

/// 每次用 token 认证都会问一次：账户被删除后，它签发过的 token 随即失效。
pub(crate) struct Accounts;

impl AuthSessionValidator for Accounts {
    async fn valid(&self, session: &StoredAuthSession) -> Result<bool, AuthError> {
        Ok(ACCOUNTS
            .iter()
            .any(|account| account.id == session.principal.subject))
    }
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: String,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let account = ACCOUNTS.iter().find(|account| account.name == login.name);
    let hash = account.map(|account| account.password_hash.to_owned());
    let matched = ctx
        .require_state::<PasswordVerifier>()?
        .verify_or_placeholder(SecretString::from(login.password), hash)
        .await?;
    let Some(account) = account.filter(|_| matched) else {
        return Err(rejected());
    };
    let options = LoginOptions {
        abilities: vec!["*".to_owned()],
        ..LoginOptions::default()
    };
    let issued = sessions(&ctx)?
        .issue_token(AuthPrincipal::new(account.id), options)
        .await?;
    Ok(issued.token.expose_secret().to_owned())
}

/// alice 是管理员，两人都能看报表；真实应用从角色表读取。
pub(crate) struct Roles;

impl GuardAccess for Roles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let admin = identity.subject() == "1";
        Ok(Grants::new(admin.then_some("admin"), ["report.view"])?)
    }
}

pub(crate) async fn reports(ctx: AppCtx) -> Result<String, AppErr> {
    let grants = ctx.grants().await?;
    grants.require_role("admin")?;
    grants.require_permission("report.view")?;
    Ok("reports\n".to_owned())
}

pub(crate) async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(format!("{}\n", identity.subject()))
}

pub(crate) async fn logout(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.require_identity().await?;
    sessions(&ctx)?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn sessions(ctx: &AppCtx) -> Result<Arc<AuthSessions>, AppErr> {
    ctx.require_state::<AuthSessions>()
}

/// 用户名不存在与密码错误给同一个答复，不暴露哪些用户名存在。
fn rejected() -> AppErr {
    AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials").with_code("invalid_credentials")
}
```

`src/main.rs`：

```rust
mod auth;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(
            AuthPlugin::new()
                .with_store(MemoryAuthStore::new(1024)?, auth::Accounts)
                .with_access(auth::Roles),
        )
        .routes(|router| {
            router
                .route("/login", post(auth::login))
                .route("/me", get(auth::me))
                .route("/me/logout", post(auth::logout))
                .route("/me/reports", get(auth::reports));
        })
        .run()
        .await
}
```

`AuthPlugin` 负责三件事：从 `Authorization: Bearer` 头里认出 token 并把身份放进请求，按路径策略拒绝没有身份的请求，以及发布签发与撤销 token 的 `AuthSessions`。

账户表与密码哈希属于应用：插件只提供 `PasswordVerifier` 校验 Argon2id 哈希，并在每次认证时调用应用实现的 `AuthSessionValidator` 确认账户仍然有效，删掉账户后它的 token 立即失效。

`login` 把查不到的账户当作 `None` 交给 `verify_or_placeholder`：插件按最近一次校验的真实哈希参数做一次同成本的 Argon2id 运算并返回 false，应用不用自备占位哈希，再与密码错误返回同一个 401：响应内容、耗时以及校验名额满时的 503 都不暴露哪些用户名存在。例外是进程内第一次真实校验之前，占位运算按 Argon2 缺省参数进行，应用调高了哈希参数时这段时间里两类账户的耗时不同。

`me` 与 `logout` 用 `ctx.require_identity().await?` 取身份：没有身份时返回 401 `unauthorized` 并带 `WWW-Authenticate`，认证存储暂时不可用时返回带 `Retry-After` 的 503 `authentication_unavailable`，客户端不会因为存储故障清掉登录态。`rejected()` 只给登录失败用。

登录表单里的用户名由未认证的请求决定，不要拿它作 `RateLimiter` 的 key，攻击者换着用户名就能填满计数表，原因见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)；按来源计数的分档与集群共享计数见 [来源 key 与限流](../../plugins/security/README.md#来源-key-与限流)。Fly 账户的登录按（用户名, 来源）、来源与账户三个维度计数失败次数，可作完整做法的参考，见 [`SECURITY.md`](../../SECURITY.md)。

## 验证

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
```

预期输出，依次是未登录、密码错误、登录后读到 subject、撤销成功、撤销后的同一个 token、没有 admin 角色的 bob、管理员 alice：

```text output
401
401
1
204
401
403
reports
```

## 生成密码哈希

代码里的密码哈希是事先生成的。生成自己的哈希用 facade 再导出的 `kxed::plugins::auth::argon2`：引入 `Argon2` 与 `PasswordHasher`，调用 `Argon2::default().hash_password(password.as_bytes())?.to_string()`，默认参数就是哈希里的 `m=19456,t=2,p=1`，盐每次随机生成。

## 账户 id 与 token 存储

账户 id 是 `"1"` 这样的数字文本：token 的 subject 同时是审计列里的操作者 id，`audit.actor_id_type` 默认 `bigint`。

`MemoryAuthStore` 把 token 记录存在进程内存里，适合单进程；N>1 时每个进程各存一份，在 A 上签发的 token 到 B 上认不出来，要把记录存进共享数据库：把 `with_store(..)` 换成 `with_database(auth::Accounts)`（加 feature `seaorm-postgres`，它同时打开 PostgreSQL 的认证存储；MySQL 与 TiDB 换成 `seaorm-mysql`），并同时注册连到这个库的 `SeaOrmPlugin`（本篇示例没有注册它），`AuthPlugin` 在 start 时建表。

session 也存进这个库时，features 加 `session`（它与 `seaorm-postgres` 一起打开 PostgreSQL 的 session 存储，MySQL 与 TiDB 同样随 `seaorm-mysql` 打开），注册 `SessionPlugin::new()` 并设 `session.backend = "database"`。

自己管理连接时，把 `SqlAuthStore` 交给 `with_store`，见 [认证合同](../AUTH.md)。带 `fabric.seeds` 启动且 `fabric.allow_process_local` 没有列出 `auth` 时，`AuthPlugin` 拒绝启动。

## 角色与权限

「这个路由要 admin 角色」这类判断分两步：应用告诉框架每个身份有哪些角色与权限，handler 里再要求其中一项。

本篇 `src/auth.rs` 里的 `Roles` 是角色与权限的来源：它实现 `kxed::access::GuardAccess`，按身份返回 `Grants`，即角色与权限两组名字，这里 alice 是 `admin`，两人都有 `report.view`。`main.rs` 在 `AuthPlugin` 上用 `with_access` 注册它；漏写时任何身份都没有角色与权限，检查一律返回 403，日志里有一条 `guard has no GuardAccess source` 的 warn。

登录时 `LoginOptions` 的 `abilities` 写 `["*"]`，token 才带上账户的全部角色与权限。`abilities` 是这个 token 能用的权限上限：只列出部分权限的 token 只在这些权限内生效，没有角色；留空时什么都没有，`/me/reports` 对它返回 403，日志里有一条 `token has no abilities` 的 warn（每个 guard 只写一次）。

handler 里只判一项时写 `ctx.require_role("admin").await?`。要判多项时像 `reports` 那样先取一次 `grants()`，再在本地逐项判断，来源只调用一次。缺少时返回 403 `forbidden`，没有登录返回 401。要在解析请求体之前就按角色拒绝，把这次检查写进提取器放在参数首位，写法见 [full-backend 的 `Operator`](../../examples/full-backend/src/access.rs)。

一组路由都要同一个角色时，把检查写成组级中间件：`async fn admins_only(ctx: AppCtx, request: Request, next: Next) -> Result<Response, AppErr>` 里调用 `ctx.require_role("admin").await?`，再在 `group` 的闭包里 `layer(from_fn(admins_only))`，完整片段见 [路由分组与局部中间件](02-http.md#路由分组与局部中间件)。中间件里的身份与角色判定和 handler 内相同，未匹配的路径不经过它。

WebSocket handler 写同样的 `socket.require_role("admin").await?`。连接上缺省每次检查都复查身份并记录活动，升级之后登出或被撤销时下一次检查返回 401；消息很密的连接用 `socket.revalidate_every(..)` 定复查间隔，写法见 [WebSocket 教程](03-websocket.md#ws-的方法)，成本见 [认证合同的撤销与活动](../AUTH.md#撤销与活动)。

durable 订阅的 `&TaskCtx`、Task、Resident 与 `#[dispatch]` 函数里也能调用同一组方法，但它们不带发起方的请求，总是返回 401，授权在发起方的 handler 里做完。

每次 `grants()` 或 `require_*` 都会调用一次来源，来源要查库时自己加缓存。权限可以写通配：`*` 覆盖全部权限，`report.*` 覆盖 `report.view`。来源故障时的状态码与名字约束见 [认证合同的角色与权限](../AUTH.md#角色与权限)；按 URL 写策略统一裁决用 authz，见 [授权](14-http-extras.md#授权)。各授权入口何时用见 [授权入口对照](../AUTH.md#授权入口对照)。

## 参考

- [`AUTH.md`](../AUTH.md)：浏览器 cookie 登录、JWT 与有状态 token 的边界、撤销合同
- [审计字段](../AUDIT.md)：操作者 id 与 `audit.actor_id_type`
- [fly-tenant 示例](../../examples/fly-tenant/README.md)：密码加 TOTP 登录的多租户后台
