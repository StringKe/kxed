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
    AuthError, AuthPrincipal, AuthSessionValidator, LoginOptions, StoredAuthSession,
};
use kxed::prelude::*;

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
        .passwords()?
        .verify_or_placeholder(SecretString::from(login.password), hash)
        .await?;
    let Some(account) = account.filter(|_| matched) else {
        return Err(rejected());
    };
    let issued = ctx
        .auth_sessions()?
        .issue_token(AuthPrincipal::new(account.id), LoginOptions::default())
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
    ctx.auth_sessions()?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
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

`AuthPlugin` 负责三件事：从 `Authorization: Bearer` 头里认出 token 并把身份放进请求，按路径策略拒绝没有身份的请求，以及发布签发与撤销 token 的 `AuthSessions`。handler 里用 `ctx.auth_sessions()?` 取它，用 `ctx.passwords()?` 取 `PasswordVerifier`。

账户表与密码哈希属于应用：插件提供 `PasswordVerifier` 生成与校验 Argon2id 哈希，并在每次认证时调用应用实现的 `AuthSessionValidator` 确认账户仍然有效，删掉账户后它的 token 立即失效。

`login` 把查不到的账户当作 `None` 交给 `verify_or_placeholder`：插件按最近一次校验的真实哈希参数做一次同成本的 Argon2id 运算并返回 false，应用不用自备占位哈希，再与密码错误返回同一个 401：响应内容、耗时以及校验名额满时的 503 都不暴露哪些用户名存在。例外是进程内第一次真实校验之前，占位运算按 Argon2 缺省参数进行，应用调高了哈希参数时这段时间里两类账户的耗时不同。

`me` 与 `logout` 用 `ctx.require_identity().await?` 取身份：没有身份时返回 401 `unauthorized` 并带 `WWW-Authenticate`，认证存储暂时不可用时返回带 `Retry-After` 的 503 `authentication_unavailable`，客户端不会因为存储故障清掉登录态。`rejected()` 只给登录失败用。

登录表单里的用户名由未认证的请求决定，不要单独拿它作 `RateLimiter` 的 key，攻击者换着用户名就能填满计数表，原因见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)；按来源计数的分档与集群共享计数见 [来源 key 与限流](../../plugins/security/README.md#来源-key-与限流)。Fly 账户的登录按（用户名, 来源）、来源与账户三个维度计数失败次数，可作完整做法的参考，见 [`SECURITY.md`](../../SECURITY.md)。

登录失败按次数锁定用 `RateLimiter` 的 `peek`、`hit`、`clear`：先 `peek(..).await?.ensure_remaining()?`，额度用完时转成 429；密码错误时 `hit(&quota, &key, 1)`；登录成功时 `clear(&quota, &key)` 清零。key 由用户名与来源 IP 组成，登录路径另配按来源的 `security.rate_limit.routes` 分档。完整示例见 [handler 内按主体限流](../../plugins/security/README.md#handler-内按主体限流)。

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

注册与改密时用 `PasswordVerifier::hash` 生成密码哈希：`ctx.passwords()?.hash(SecretString::from(password)).await?` 返回 PHC 字符串，参数取 `auth.password.hash_*`，运算在受管阻塞 task 里进行。改用 cookie 登录（`AuthSessions::login`）时，登录表单的「记住我」勾选传给 `LoginOptions { remember, ..LoginOptions::default() }`，认证记录与 cookie 的期限改取 `auth.stateful.remember_lifetime`；token 签发不接受它。

## 账户 id 与 token 存储

账户 id 是 `"1"` 这样的数字文本：token 的 subject 也是审计列里的操作者 id，`audit.actor_id_type` 默认 `bigint`。`MemoryAuthStore` 把 token 记录存在进程内存里；N>1 时每个进程各存一份，A 签发的 token 到 B 上认不出，记录要存进共享库：把 `with_store(..)` 换成 `with_database(auth::Accounts)`（加 feature `seaorm-postgres`，它也打开 PostgreSQL 的认证存储；MySQL 与 TiDB 换成 `seaorm-mysql`），并注册连到这个库的 `SeaOrmPlugin`，`AuthPlugin` 在 start 时建表。

session 也存进这个库时，features 加 `session`（它与 `seaorm-postgres` 一起打开 PostgreSQL 的 session 存储，MySQL 与 TiDB 同样随 `seaorm-mysql` 打开），注册 `SessionPlugin::new()` 并设 `session.backend = "database"`。自己管理连接时，把 `SqlAuthStore` 交给 `with_store`，见 [认证合同](../AUTH.md)。带 `fabric.seeds` 启动且 `fabric.allow_process_local` 没有列出 `auth` 时，`AuthPlugin` 拒绝启动。

## 角色与权限

「这个路由要 admin 角色」这类判断分两步：应用告诉框架每个身份有哪些角色与权限，handler 里再要求其中一项。本篇 `src/auth.rs` 里的 `Roles` 是角色与权限的来源：它实现 `kxed::access::GuardAccess`，按身份返回 `Grants`，即角色与权限两组名字，这里 alice 是 `admin`，两人都有 `report.view`。`main.rs` 在 `AuthPlugin` 上用 `with_access` 注册它；漏写时任何身份都没有角色与权限，检查一律返回 403，日志里有一条 `guard has no GuardAccess source` 的 warn。

`LoginOptions::default()` 的 `abilities` 是 `["*"]`，登录签出的 token 带账户的全部角色与权限。`abilities` 是这个 token 能用的权限上限：只列出部分权限的 token 只在这些权限内生效，没有角色；显式写空表时什么都没有，`/me/reports` 对它返回 403。handler 里只判一项时写 `ctx.require_role("admin").await?`。要判多项时像 `reports` 那样先取一次 `grants()`，再在本地逐项判断，来源只调用一次。缺少时返回 403 `forbidden`，没有登录返回 401。

一组路由都要同一个角色或权限时，在 `group` 的闭包里写 `.layer(require_role("admin"))` 或 `.layer(require_permission("report.view"))`（两者都在 prelude 里），单条路由写在 `get(h).layer(..)` 上，完整片段见 [路由分组与局部中间件](02-http.md#路由分组与局部中间件)。layer 里的判定与 handler 内相同，在解析请求体之前拒绝，未匹配的路径不经过它；[full-backend 示例](../../examples/full-backend/src/main.rs) 的 operator 入口就是这样保护的。

WebSocket handler 写同样的 `socket.require_role("admin").await?`。连接上缺省每次检查都复查身份并记录活动，升级之后登出或被撤销时下一次检查返回 401；消息很密的连接用 `socket.revalidate_every(..)` 定复查间隔，写法见 [WebSocket 教程](03-websocket.md#ws-的方法)，成本见 [认证合同的撤销与活动](../AUTH.md#撤销与活动)。

每次 `grants()` 或 `require_*` 都会调用一次来源，来源要查库时自己加缓存。权限可以写通配：`*` 覆盖全部权限，`report.*` 覆盖 `report.view`。来源故障时的状态码与名字约束见 [认证合同的角色与权限](../AUTH.md#角色与权限)；按 URL 写策略统一裁决用 authz，见下一节 [授权](#授权)。各授权入口何时用见 [授权入口对照](../AUTH.md#授权入口对照)。

## 授权

开 facade feature `authz`，在 `AuthPlugin` 之后注册 `AuthorizationPlugin::new()`。`authorization` 配置段默认拒绝，按 `policies` 与 `grouping` 在 HTTP 层裁决每个请求，handler 不用写判断。按路径加 method 单独裁决时，handler 用 `ctx.authorization()?` 取 `AuthorizationService` 调 `authorize_path`，拒绝时 `?` 返回 403 `forbidden`（按业务对象裁决用下文的 Policy）：

<!-- 不编译：需要 auth 与 authz feature 和认证配置，完整写法见 authz README -->
```rust,ignore
use kxed::plugins::{auth::AuthPlugin, authz::AuthorizationPlugin};

async fn report(ctx: AppCtx, Path(id): Path<String>) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.authorization()?.authorize_path(&identity, &format!("/reports/{id}"), "GET").await?;
    Ok(format!("report {id}"))
}

let app = App::new().plugin(AuthPlugin::new()).plugin(AuthorizationPlugin::new()).routes(|router| {
    router.route("/reports/{id}", get(report));
});
```

policy 的写法、deny 覆盖 allow 与受限 token 的裁决见 [authz README](../../plugins/authz/README.md)；只按角色或权限判断时用上一节的 `ctx.require_role` 与 `require_permission`。

## 对象级授权

「只有作者能改这篇文章」要看具体对象，角色与权限判断不了。为资源类型写一个 Policy，在 `App` 上登记，handler 里先取出对象再判定：

<!-- 不编译：Post 与 find_post 是业务代码，需要 auth feature 与认证配置 -->
```rust,ignore
use kxed::identity::Identity;
use kxed::prelude::*;

struct PostPolicy;

impl Policy<Post> for PostPolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, post: &Post) -> Decision {
        match action {
            "view" => Decision::Allow,
            "update" => (grants.has_permission("posts.update") && post.author_id == who.subject()).into(),
            _ => Decision::Deny,
        }
    }
}

async fn update(ctx: AppCtx, Path(id): Path<u64>) -> Result<&'static str, AppErr> {
    let post = find_post(&ctx, id).await?;
    ctx.authorize("update", &post).await?;
    Ok("updated")
}

App::new()
    .policy::<Post>(PostPolicy)
    .gate_before(|_, grants| grants.has_role("super-admin").then_some(Decision::Allow));
```

`Decision::Deny` 返回 403，`Decision::NotFound` 返回 404，不让对方知道对象存在。`gate_before` 的规则先于全部 Policy 执行，返回 `Some` 时直接生效，适合超级管理员这类全局放行。只想决定界面上是否显示某个按钮时写 `ctx.can("update", &post).await?`，拒绝时得到 `false`。忘记登记 Policy 的类型返回 500 `policy_missing`，结论与状态码的完整表见 [认证合同的对象级授权](../AUTH.md#对象级授权)。

Task、Resident、durable 订阅与 `#[dispatch]` 函数里没有请求身份，`require_*` 与 `authorize` 总是返回 401。handler 用 `who.for_task()` 把当前身份写成 `TaskIdentity` 字段放进 Task，Task 里代它判定（对应 Laravel 的 `Gate::forUser($user)`）：

<!-- 不编译：Post 与 find_post 是业务代码，需要 auth feature 与认证配置 -->
```rust,ignore
use kxed::identity::TaskIdentity;
use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
struct PublishPost {
    who: TaskIdentity,
    post_id: u64,
}

#[task]
impl NormalTask for PublishPost {
    async fn run(self, ctx: &TaskCtx) -> Result<(), AppErr> {
        let post = find_post(ctx, self.post_id).await?;
        ctx.authorize_as(&self.who, "update", &post).await?;
        Ok(())
    }
}

async fn publish(ctx: AppCtx, Path(id): Path<u64>) -> Result<&'static str, AppErr> {
    let who = ctx.require_identity().await?;
    ctx.submit(PublishPost { who: who.for_task(), post_id: id }).await?;
    Ok("queued")
}
```

写进 payload 的是 guard、subject、tenant、scheme 与 metadata，认证会话不写出，Task 判定时不复查登出与撤销；要以执行时刻的账户状态为准时，Task 按 `who.subject()` 重新查账户。请求体里的身份是客户端自报的：`Identity` 不能反序列化，请求体类型里写它编译不过；`TaskIdentity` 只在框架解 Task 与 Resident payload 时能读回，Task 结构体兼作 `Json<..>` 请求体时请求在解码阶段被拒绝，所以请求体另写一个不含身份的结构体。

Livecell 页面写 `self.app.authorize(viewer, "update", &post).await?`，Fly Resource 的 `access` 取出记录后返回 `self.app.record_access(viewer, &post).await`，同一个 Policy 不必再写一遍。handler 的找不到分支写 `AppErr::not_found()`，隐藏对象与不存在的对象响应才完全相同。

## 加密与签名

退订链接、邀请 token、购物车 cookie 这类数据交给客户端保存时，要防篡改或不让客户端读到。先配置 `app.key`：用 `openssl rand 64 | base64 | tr -d '\n'` 生成，放进 `KXED__APP__KEY`，集群内每个进程取同一个值。

prelude 匿名引入 `AppCtxCrypto`，任何上下文直接用 `ctx.crypto()?` 加解密、`ctx.signer()?` 签发 URL 与 token；`Cookies` 是 handler 参数，写入在响应时变成 `Set-Cookie`：

<!-- 不编译：片段 -->
```rust,ignore
use std::time::Duration;

async fn invite(ctx: AppCtx) -> Result<String, AppErr> {
    let link = ctx.signer()?.sign_url("/unsubscribe?u=7", Some(Duration::from_secs(86_400)))?;
    let token = ctx.signer()?.sign_token("invite", &7u64, Duration::from_secs(3_600))?;
    let secret = ctx.crypto()?.encrypt_json(&serde_json::json!({"card": "4242"}))?;
    Ok(format!("{link} {token} {secret}"))
}

async fn cart(cookies: Cookies) -> Result<&'static str, AppErr> {
    cookies.add_private(Cookie::new("cart", "sku-7"))?;
    Ok("ok")
}

router.route("/unsubscribe", get(|| async { "unsubscribed" }).layer(require_signature()));
```

签名无效、被改过或过期返回 403 `invalid_signature`；`require_signature()` 挂在路由上，handler 只会收到签过名的请求。`sign_token` 只签不加密，持有者能读到载荷，需要保密的内容用 `encrypt_json`。`sign_url` 默认返回站内地址，配置 `app.url` 后返回绝对地址。轮换时新 key 写进 `app.key`、旧 key 放进 `app.previous_keys`，旧 key 签发的内容在过渡期仍能验过。格式与轮换步骤见 [crypto README](../../crates/core/src/crypto/README.md)。

`Cookies::add` 系列缺省带 `Secure`，`app.url` 写明 `http://` 时不带；`add_signed` 与 `add_private` 把 `Max-Age` 或 `Expires` 写进值里，过期后 `get_signed`、`get_private` 返回 `None`。

## 接收 webhook

支付、代码托管这类第三方回调要先确认是对方发的。为每个来源定义一个类型，`NAME` 对应配置 `webhooks.<name>`，`SCHEME` 声明对方的签名格式，缺省 `Kxed`；handler 参数写 `VerifiedWebhook<来源>`：

<!-- 不编译：片段 -->
```rust,ignore
struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
    const SCHEME: WebhookScheme = WebhookScheme::Stripe;
}

#[derive(Deserialize)]
struct BillingEvent { id: String }

async fn billing_hook(hook: VerifiedWebhook<Billing>) -> Result<StatusCode, AppErr> {
    let event: BillingEvent = hook.json()?;
    record_once(&event.id).await?;
    Ok(StatusCode::NO_CONTENT)
}

router.route("/hooks/billing", post(billing_hook));
```

`SCHEME` 取下表的 `WebhookScheme`，`secret` 填对方控制台给的签名密钥原文，通常经环境变量 `KXED__WEBHOOKS__BILLING__SECRET` 注入：

| 对方 | `SCHEME` 与配置的 `scheme` | 校验的头 | `secret` |
| --- | --- | --- | --- |
| Stripe | `Stripe`，`stripe` | `Stripe-Signature`（`t=`、`v1=`） | endpoint 的 `whsec_...` |
| GitHub | `Github`，`github` | `X-Hub-Signature-256` | webhook 设置里的 Secret |
| Standard Webhooks（Svix、Clerk、Resend 等） | `StandardWebhooks`，`standard_webhooks` | `webhook-id`、`webhook-timestamp`、`webhook-signature`，也认 `svix-` 前缀 | `whsec_` 开头的 base64 |
| 另一个自己写的服务或 kxed 应用 | `Kxed`（缺省），`kxed` | `Kxed-Signature`、`Kxed-Timestamp` | 双方约定的随机串 |

配置 `webhooks.<name>.scheme` 可选，写了要与 `SCHEME` 相同，不同时请求返回 500 `webhook_scheme_mismatch`。`kxed` 以外的格式必须配置 `secret`，缺了或解不开时请求返回 500 `webhook_secret_invalid`；配置里写了 `scheme` 时，`config check` 与启动就会失败。

对方轮换密钥时，新值写进 `secret`，旧值放进 `webhooks.<name>.previous_secrets`，过渡期内两把签的回调都能验过。签名按原始 body 计算，验过之后 `json()` 才解码。签名不符、缺头或时间戳与本机相差超过 5 分钟都返回 403 `invalid_signature`。GitHub 的签名不带时间戳，没有时间窗。

5 分钟内的重放不拦截。开 `cache` feature 后用 `ctx.cache()?.once(&hook, async { .. }).await?` 去重：第一次见到时运行 `async` 块，返回 `Some`；原样重放返回 `None`。块返回 `Err`、panic 或请求被取消时撤销去重键，对方原样重投会再处理。Standard Webhooks 与 GitHub 的重投与首次投递是同一个键，GitHub 格式保留 72 小时。键只由签名覆盖的内容算出，`X-GitHub-Delivery` 不在签名范围内，不能作去重键。

多进程部署要用 Redis 后端的 cache 才是全集群去重。Redis 主节点故障切换期间写入的键可能丢失，`kxed` 与 Stripe 格式重投时也会换出新键，业务仍要按事件 id 幂等，上例的 `record_once` 代表这部分代码，取舍见 [SECURITY.md](../../SECURITY.md#入站-webhook)。

`kxed` 格式不写 `secret` 时，密钥从本应用的 `app.key` 派生，只适合同一个应用的进程之间互相回调。两个不同的应用之间配同一个显式 `secret`，不要为此共用 `app.key`：`app.key` 还保护 cookie、签名 URL 与加密数据，共用后一个应用被攻破，另一个的这些边界一起失效。测试里用 `Webhook::new(WebhookScheme::Stripe, "whsec_test")?.sign(&body)` 生成对方会发的头；发送方用 `ctx.webhook::<Billing>()?.sign(&body)` 得到本来源格式的头，附在出站请求上。各格式的细节见 [SPEC 的加密与签名](../SPEC.md#加密与签名)。

## 参考

- [`AUTH.md`](../AUTH.md)：浏览器 cookie 登录、JWT 与有状态 token 的边界、撤销合同
- [auth README 的 JSON 两步登录](../../plugins/auth/README.md#json-两步登录)：SPA 与移动端的密码加 TOTP 或恢复码登录，challenge 绑定安全戳，第二步按账户限次；账户在 Fly 时用 `FlySecondFactors`
- [审计字段](../AUDIT.md)：操作者 id 与 `audit.actor_id_type`
- [fly-tenant 示例](../../examples/fly-tenant/README.md)：密码加 TOTP 登录的多租户后台
