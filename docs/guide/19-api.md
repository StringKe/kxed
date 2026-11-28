# JSON API

对外 Procedure 注册 `OpenApiPlugin` 后自动进入 `/openapi.json`，手写原生 HTTP 路由时才需按本篇加文档注解。本篇实现原生分页接口与出站调用，并定制完整的用户注册登录路由。

## 编写分页接口与文档

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)，Procedure 的自动文档用法见 [Procedure](23-procedures.md)。

第 1 步，新建 `Cargo.toml`：

```toml
[package]
name = "guide-api"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.2-alpha", features = ["openapi"] }
```

第 2 步，新建 `config/openapi.toml`：

```toml
title = "Books API"
```

第 3 步，挂载原生分页路由并接入文档插件，写 `src/main.rs`：

```rust
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

/// HTTP 方法、路径、参数与返回类型在宏里声明一次，路由与文档共用。
#[utoipa::path(get, path = "/books", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn books(page: PageQuery) -> Result<Collection<String>, AppErr> {
    let rows = BOOKS.iter().skip(page.offset() as usize).take(page.per_page() as usize).map(|s| (*s).to_owned()).collect();
    Ok(Collection::paged(rows, BOOKS.len() as u64, &page))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(OpenApiPlugin::new())
        .routes(|router| {
            router.api(routes!(books));
        })
        .run()
        .await
}
```

- `OpenApiPlugin::new()` 在 `/openapi.json` 自动合并导出全部对外 Procedure 与原生 `router.api` 路由，文档标题读取 `config/openapi.toml`。
- `router.api(routes!(books))` 直接按 `#[utoipa::path]` 上的方法与路径注册路由，避免在宏与路由表里重复写两遍路径。

## 验证

启动 `cargo run`，另开终端测试列表分页、越界页大小拦截与 OpenAPI JSON 导出：

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/books?page=2&per_page=2'; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/books?per_page=500'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"title":"Books API"'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"/books"'
```

预期输出：

```text output
{"data":["Emma","Ulysses"],"meta":{"page":2,"per_page":2,"total":5,"last_page":3},"links":{"first":"/books?per_page=2&page=1","last":"/books?per_page=2&page=3","prev":"/books?per_page=2&page=1","next":"/books?per_page=2&page=3"}}
400
"title":"Books API"
"/books"
```

- `GET /books?page=2&per_page=2` 返回标准 `data`、`meta`、`links` 结构，上下页链接自动保留 `per_page=2`。
- `per_page=500` 超出单页上限 `100` 返回 `400`；`/openapi.json` 包含文档标题与 `/books` 路由定义。

## 列表分页

框架内置页码分页与游标分页两种响应包装（字段合同见 [SPEC 能力边界](../SPEC.md#11-能力边界)）：

| 分页方式 | 提取器与查询参数 | 构造方法 | 适用场景 |
| --- | --- | --- | --- |
| 页码分页 | `PageQuery`（`?page=2&per_page=20`，默认 15、上限 100） | `Collection::paged(rows, total, &page)` | 需要展示总条数与任意跳页的后台列表 |
| 游标分页 | `CursorQuery`（`?after=<游标>&limit=20`，上限 100） | `Collection::cursored(..)` | 深翻页性能敏感的大表无限滚动列表 |

- **非法参数与数据库查询**：页码或单页条数越界、非整数时统一返回 400 `invalid_page`（带 `parameter` 字段指明出错参数）；SeaORM 查询可直接链式调用 `.paginate_json(&db, &page)`（见 [关系数据库](16-database.md#增删改查与分页)）。

## OpenAPI 文档

- **Procedure 免注解收录**：标了 `#[query]`、`#[mutation]`、`#[subscription]` 的对外接口自动生成 `/_rpc/{name}` 及绑定的 REST 路径文档，路径参数、查询参数与自定义状态码均自动推导。
- **原生路由分组规则**：`router.api(routes!(..))` 放在 `router.group("/v1", ..)` 内会自动继承 `/v1` 前缀；单次 `routes!(..)` 只能放同一路径下的不同方法（如 `routes!(show, update, destroy)`），不同路径请拆成多次 `router.api(..)`。
- **自定义类型与调试页**：业务结构体派生 `ToSchema`（已由 `prelude` 导出，详见 [openapi README](../../crates/plugins/docs/OPENAPI.md)）；配置 `openapi.docs_path` 可开启 Scalar 在线调试页（若启用了 `AuthPlugin`，需将该路径加入 `auth.anonymous_paths`）。

## 调用第三方 HTTP API

开启 `http-client` 特性并注册 `HttpClientPlugin` 后，handler、Task 与 durable 订阅均可通过 `ctx.http()?` 发起出站请求：

<!-- 不编译：需要开启 http-client 特性，完整写法见 http-client README -->
```rust,ignore
use kxed::plugins::http_client::HttpClientPlugin;

#[derive(Deserialize, Serialize)]
struct Rate {
    usd: f64,
}

async fn rate(ctx: AppCtx) -> Result<Json<Rate>, AppErr> {
    let rate: Rate = ctx
        .http()?
        .get("https://api.example.com/rate")
        .retry(3, std::time::Duration::from_millis(200))
        .receive_json()
        .await?;
    Ok(Json(rate))
}

let app = App::new().plugin(HttpClientPlugin::new()).routes(|router| {
    router.route("/rate", get(rate));
});
```

- **超时、重试与错误转换**：出站调用继承当前请求或 Task 的剩余期限；连接失败与上游 503/429 转 503，超时转 504，其余上游错误转 502，`.retry(..)` 仅重发可重试故障（测试替身 `HttpFake` 见 [http-client README](../../crates/plugins/docs/HTTP-CLIENT.md)）。
- **防 SSRF 保护**：默认只跟随同源重定向；请求地址包含用户可控输入时，调用 `ctx.http()?.only_public_targets()` 阻断回环、内网与云厂商元数据地址。

## 用户账户与登录

> [!TIP]
> 直接采用默认路径时，注册 `AccountApiPlugin::new("/api/auth").with_registration()` 一行即可获得完整的注册、登录与两步验证路由（见 [认证](13-auth.md#内建账户-json-路由与存储)）。需要自定义路径（如 `DELETE /me`）或返回结构时，按以下步骤调用 `ctx.accounts()?` 组装。

开启认证、数据库与限流特性后，到这一步 `Cargo.toml` 的完整内容是：

```toml
[package]
name = "guide-api"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.2-alpha", features = ["openapi", "auth", "seaorm-sqlite", "security"] }
```

新建 `config/database.toml`：

```toml
url = "sqlite://accounts.sqlite?mode=rwc"
```

新建 `config/auth.toml`：

```toml
default_policy = "anonymous"
required_paths = ["/me", "/logout"]
```

新建 `config/security.toml`：

```toml
[[rate_limit.routes]]
path_prefix = "/login"
requests_per_minute = 5
burst = 5

[[rate_limit.routes]]
path_prefix = "/register"
requests_per_minute = 5
burst = 5
```

新建 `src/accounts.rs`：

```rust
use kxed::config::SecretString;
use kxed::plugins::auth::{AuthPrincipal, LoginOptions, LoginStep, TotpEnrollment};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct Credentials { username: String, password: SecretString }

#[derive(Deserialize)]
pub(crate) struct TwoFactor { challenge: String, code: String }

#[derive(Deserialize)]
pub(crate) struct Password { password: SecretString }

#[derive(Deserialize)]
pub(crate) struct EnableTotp { setup: String, code: String }

async fn token(ctx: &AppCtx, principal: AuthPrincipal) -> Result<Json<Value>, AppErr> {
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(Json(json!({ "token": issued.token.expose_secret() })))
}

pub(crate) async fn register(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.register(&form.username, form.password).await?;
    token(&ctx, principal).await
}

pub(crate) async fn login(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    match ctx.accounts()?.login(&form.username, form.password).await? {
        LoginStep::Authenticated(principal) => token(&ctx, principal).await,
        LoginStep::Challenge(challenge) => Ok(Json(json!({ "two_factor": challenge }))),
    }
}

pub(crate) async fn two_factor(ctx: AppCtx, Json(form): Json<TwoFactor>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.verify(&form.challenge, &form.code).await?;
    token(&ctx, principal).await
}

pub(crate) async fn me(ctx: AppCtx) -> Result<Json<Value>, AppErr> {
    let user = ctx.accounts()?.current(&ctx.require_identity().await?).await?;
    Ok(Json(json!({ "id": user.id, "username": user.username, "two_factor": user.totp_secret.is_some() })))
}

pub(crate) async fn confirm_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<Json<Value>, AppErr> {
    let identity = ctx.require_identity().await?;
    let confirmation = ctx.accounts()?.confirm_password(&identity, form.password).await?;
    Ok(Json(json!({ "confirmation": confirmation })))
}

pub(crate) async fn change_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.change_password(&ctx.require_identity().await?, form.password).await?;
    token(&ctx, principal).await
}

pub(crate) async fn begin_totp(ctx: AppCtx) -> Result<Json<TotpEnrollment>, AppErr> {
    let identity = ctx.require_identity().await?;
    let accounts = ctx.accounts()?;
    let user = accounts.current(&identity).await?;
    Ok(Json(accounts.totp_setup().begin(&identity, "Books API", &user.username).await?))
}

pub(crate) async fn confirm_totp(ctx: AppCtx, Json(form): Json<EnableTotp>) -> Result<Json<Vec<String>>, AppErr> {
    let identity = ctx.require_identity().await?;
    let codes = ctx.accounts()?.totp_setup().confirm(&identity, &form.setup, &form.code).await?;
    Ok(Json(codes))
}

pub(crate) async fn recovery_codes(ctx: AppCtx) -> Result<Json<Vec<String>>, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Json(ctx.accounts()?.totp_setup().regenerate_recovery_codes(&identity).await?))
}

pub(crate) async fn disable_totp(ctx: AppCtx) -> Result<(), AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.accounts()?.totp_setup().disable(&identity).await
}

pub(crate) async fn logout(ctx: AppCtx) -> Result<(), AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.auth_sessions()?.revoke_current(&identity).await?;
    Ok(())
}

pub(crate) async fn delete_me(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    ctx.accounts()?.delete_current(&ctx.require_identity().await?).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

注册认证与数据库插件并挂载全部账户路由后，到这一步 `src/main.rs` 的完整内容是：

```rust
mod accounts;

use kxed::plugins::auth::{require_recent_auth, AuthPlugin};
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use std::time::Duration;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

#[utoipa::path(get, path = "/books", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn books(page: PageQuery) -> Result<Collection<String>, AppErr> {
    let rows = BOOKS.iter().skip(page.offset() as usize).take(page.per_page() as usize).map(|s| (*s).to_owned()).collect();
    Ok(Collection::paged(rows, BOOKS.len() as u64, &page))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let confirmed = require_recent_auth(Duration::from_secs(900));
    App::new()
        .plugin(OpenApiPlugin::new())
        .plugin(SecurityPlugin::new())
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .routes(move |router| {
            router.api(routes!(books));
            router
                .route("/register", post(accounts::register))
                .route("/login", post(accounts::login))
                .route("/login/two-factor", post(accounts::two_factor))
                .route("/logout", post(accounts::logout))
                .route("/me", get(accounts::me))
                .route("/me", delete(accounts::delete_me).layer(confirmed))
                .route("/me/confirm-password", post(accounts::confirm_password))
                .route("/me/password", put(accounts::change_password).layer(confirmed))
                .route("/me/two-factor", post(accounts::begin_totp).delete(accounts::disable_totp).layer(confirmed))
                .route("/me/two-factor/confirm", post(accounts::confirm_totp).layer(confirmed))
                .route("/me/two-factor/recovery-codes", post(accounts::recovery_codes).layer(confirmed));
        })
        .run()
        .await
}
```

- **自动建表与前缀限流**：`with_accounts()` 启动时自动创建 `kxed_users` 与恢复码表（请将 `accounts.sqlite*` 加入 `.gitignore`），修改密码会使旧 token 立即失效；`rate_limit.routes` 按最长前缀匹配，`/login/two-factor` 自动共享 `/login` 限流配额。
- **敏感操作二次确认**：改密、销户与 TOTP 路由需先调 `POST /me/confirm-password` 取确认凭据放入 `x-password-confirmation` 头（见 [认证](13-auth.md#确认密码与两步验证设置)）；被外键引用时 `delete_current` 回 409 `account_referenced`，可在写事务内先删业务行再调 `delete_current_within(&txn, &identity)`。

## 验证账户

生成加密主密钥写入 `config/app.toml`，重启进程后依次验证注册、登录、登出与二次确认销户：

```bash exec
printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > config/app.toml
```

```bash run
cargo run
```

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"username":"Alice","password":"correct horse battery"}' http://127.0.0.1:8080/register
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"username":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/register
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"username":"bob","password":"short"}' http://127.0.0.1:8080/register
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"username":"alice","password":"wrong horse battery"}' http://127.0.0.1:8080/login
TOKEN=$(curl --fail --silent -H 'content-type: application/json' -d '{"username":"ALICE","password":"correct horse battery"}' http://127.0.0.1:8080/login | grep -o '"token":"[^"]*"' | cut -d '"' -f 4)
curl --fail --silent -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me | grep -o '"username":"[^"]*"'
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/logout
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
TOKEN=$(curl --fail --silent -H 'content-type: application/json' -d '{"username":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login | grep -o '"token":"[^"]*"' | cut -d '"' -f 4)
CONFIRMED=$(curl --fail --silent -H "authorization: Bearer $TOKEN" -H 'content-type: application/json' -d '{"password":"correct horse battery"}' http://127.0.0.1:8080/me/confirm-password | grep -o '"confirmation":"[^"]*"' | cut -d '"' -f 4)
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE -H "authorization: Bearer $TOKEN" -H "x-password-confirmation: $CONFIRMED" http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
```

预期输出：

```text output
200
409
422
401
"username":"alice"
200
401
204
401
```

- 前 7 行验证了注册成功 `200`、用户名不区分大小写判重 `409`、弱密码拦截 `422`、错密拦截 `401`、归一化小写用户名读取以及登出后旧 token 返回 `401`。
- 后 2 行验证了携带密码确认头注销账户返回 `204` 且原 token 立即失效（运维重置密码与 TOTP 命令见 [运维命令](09-commands.md#内建命令)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| `routes!(a, b)` 编译报错路径冲突 | 单次 `routes!` 宏只接受同一路径下的不同 HTTP 方法 | 不同 URL 路径的接口拆成多次 `.api(routes!(..))` 调用 |
| 访问 `/openapi.json` 或文档页返回 `401` | `AuthPlugin` 默认 `default_policy = "required"` 拦截了匿名文档请求 | 开发环境将该路径加入 `auth.anonymous_paths` |
| 注销账户 `delete_current` 返回 `409` `account_referenced` | 业务表仍有外键关联该用户 ID | 在 `begin_write` 事务内先清理或转移业务行，再调 `delete_current_within(&txn, &identity)` |
| `ctx.http()` 请求返回 `422` `http_client_private_target_denied` | 开启了 `.only_public_targets()` 防 SSRF，目标域名解析到了内网或回环地址 | 调用自有内网服务不加 `.only_public_targets()`，仅对用户输入的 URL 开启该检查 |

## 参考

- [openapi README](../../crates/plugins/docs/OPENAPI.md)：OpenAPI 配置项、Procedure 与原生路由文档合并细节
- [SPEC 能力边界](../SPEC.md#11-能力边界)：分页响应字段与游标编码规格
- [auth README 的 SeaORM 账户表](../../crates/plugins/docs/AUTH-README.md#seaorm-账户表)：登录防刷配额、账户表结构与两步验证接口
