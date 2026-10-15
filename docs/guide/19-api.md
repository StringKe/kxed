# JSON API：分页列表与 OpenAPI 文档

本篇写一个分页的图书列表接口，用同一条路由登记生成 OpenAPI 文档。

## 写代码

新建 `Cargo.toml`，`features` 打开 `openapi`：

```toml
[package]
name = "guide-api"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["openapi"] }
```

文档的标题取配置 `openapi.title`。

新建 `config/openapi.toml`：

```toml
title = "Books API"
```

新建 `src/main.rs`：

```rust
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

/// 方法、路径、参数与响应只写在这里，`router.api` 按它挂路由并写进文档。
#[utoipa::path(get, path = "/books", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn books(page: PageQuery) -> Result<Collection<String>, AppErr> {
    let rows = BOOKS
        .iter()
        .skip(page.offset() as usize)
        .take(page.per_page() as usize)
        .map(|title| (*title).to_owned())
        .collect();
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

`router.api(routes!(books))` 读出 `#[utoipa::path]` 写的方法与路径，挂上路由并把这一条写进文档；`OpenApiPlugin` 在 `/openapi.json` 返回整份文档。

## 验证

读第 2 页、每页 2 本，再传一个越界的 `per_page`，最后从文档里取出标题与路径：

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

## 列表分页

列表接口的参数写 `PageQuery`（`?page=2&per_page=20`），返回 `Collection::paged(rows, total, &page)`，查询的偏移取 `page.offset()`。`per_page` 缺省 15、上限 100，越界或不是整数是 400 `invalid_page`，响应的 `parameter` 指出哪个参数；超过最后一页返回空 `data`。

响应是 `{data, meta, links}`，翻页链接保留请求里的其余查询参数。大表或无限滚动用 `CursorQuery`（`?after=<游标>&limit=20`）与 `Collection::cursored`。字段与游标格式见 [SPEC 能力边界的 JSON 列表分页](../SPEC.md#11-能力边界)；查库取一页见 [关系数据库](16-database.md#增删改查与分页) 的 `index`，以 `.paginate_json(&*db, &page)` 收尾，先数总数再取本页；数据不在 SQL 里时手写 `Collection::paged`，见 [full-backend](../../examples/full-backend/README.md#分页列表对象级授权与出站-http) 的 `GET /reports`。

## OpenAPI 文档

路由的方法与路径写在 `#[utoipa::path]` 里，路由表只写 `router.api(routes!(..))`，不再另写 `.route(path, get(h))`，两处不会写得不一致。`router.group("/v1", ..)` 里登记的 api 路由，文档路径同样带 `/v1`；`./app routes` 照常列出它们。

一次 `routes!` 只放同一路径上的 handler，例如 `routes!(show, update, destroy)`；路径不同的 handler 分开写两次 `router.api(..)`，写进同一次 `routes!` 时启动失败。`PageQuery`、`CursorQuery`、`Collection<T>` 与 `AppErr` 自带 schema，业务结构体加 `#[derive(utoipa::ToSchema)]`，`utoipa` 照本篇经 `kxed::plugins::openapi::utoipa` 引入，不用直接依赖，写法见 [openapi README](../../plugins/openapi/README.md)；full-backend 的全部 HTTP 路由是更完整的可运行版本。

`openapi.docs_path` 设了才挂 Scalar 参考页。注册了 `AuthPlugin` 时，文档路径要写进 `auth.anonymous_paths` 才能匿名读取。

## 调用第三方 HTTP API

开 facade feature `http-client`，注册 `HttpClientPlugin::new()`。prelude 匿名引入 `AppCtxHttp`，handler、Task 与 durable 订阅直接用 `ctx.http()?` 调第三方 API：

<!-- 不编译：需要 http-client feature，完整写法见 http-client README -->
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

每次尝试的期限不超过 handler 剩余的 `server.http.handler_timeout`，Task 里不超过 Task 的期限。失败经 `?` 转成 `AppErr`，连接失败与上游 503、429 转 503，超时转 504，上游其余 5xx、4xx 转 502；`retry` 按 [重试与错误分类](04-tasks.md#重试与错误分类) 只重发可重发的结局。测试把 `HttpFake::new().route(..)` 经 `App::provide` 交给应用，分类表、`Retry-After`、配置键与断言见 [http-client README](../../plugins/http-client/README.md)。

重定向只在同一 origin 内跟随；URL 来自用户输入时用 `ctx.http()?.only_public_targets()` 发出，回环、私网与云元数据地址在建连前被拒，见 http-client README「重定向与 SSRF」。

## 用户账户与登录

给这个 API 加上注册、登录、改密与两步验证，用户表由框架建好，对应 Laravel Fortify。features 加上 `auth`、`seaorm-sqlite` 与 `security`，`Cargo.toml` 完整内容是：

```toml
[package]
name = "guide-api"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["openapi", "auth", "seaorm-sqlite", "security"] }
```

新建 `config/database.toml`，账户存在这个库里：

```toml
url = "sqlite://accounts.sqlite?mode=rwc"
```

新建 `config/auth.toml`，图书列表与文档保持公开，只有 `/me` 与 `/logout` 要求登录：

```toml
default_policy = "anonymous"
required_paths = ["/me", "/logout"]
```

`/login` 与 `/register` 不需要身份，按来源限速：每个来源每分钟补 5 次、最多连续 5 次。分档按最长前缀匹配，两步登录的 `/login/two-factor` 也归入 `/login` 这一档，启用了 TOTP 的用户一次完整登录用掉 2 次；要分开计时给 `/login/two-factor` 另配一档。新建 `config/security.toml`：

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
use kxed::plugins::auth::{AccountLogin, AuthPrincipal, LoginOptions, TotpEnrollment};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct Credentials {
    username: String,
    password: SecretString,
}

#[derive(Deserialize)]
pub(crate) struct SecondFactor {
    challenge: String,
    code: String,
}

#[derive(Deserialize)]
pub(crate) struct Password {
    password: SecretString,
}

#[derive(Deserialize)]
pub(crate) struct EnableTotp {
    setup: String,
    code: String,
}

async fn token(ctx: &AppCtx, principal: AuthPrincipal) -> Result<Json<Value>, AppErr> {
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(Json(json!({ "token": issued.token.expose_secret() })))
}

/// 注册即登录，返回 `{"token": ..}`。
pub(crate) async fn register(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.register(&form.username, form.password).await?;
    token(&ctx, principal).await
}

/// 启用了 TOTP 的账户只拿到 `two_factor`，带着它与验证器 App 的码再调 `/login/two-factor`。
pub(crate) async fn login(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    match ctx.accounts()?.login(&form.username, form.password).await? {
        AccountLogin::Authenticated(principal) => token(&ctx, principal).await,
        AccountLogin::Challenge(principal) => Ok(Json(json!({ "two_factor": ctx.two_factor_login()?.challenge(&principal)? }))),
    }
}

pub(crate) async fn two_factor(ctx: AppCtx, Json(form): Json<SecondFactor>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.two_factor_login()?.open(&form.challenge)?.verify(&ctx.accounts()?, &form.code).await?;
    token(&ctx, principal).await
}

pub(crate) async fn me(ctx: AppCtx) -> Result<Json<Value>, AppErr> {
    let user = ctx.accounts()?.current(&ctx.require_identity().await?).await?;
    Ok(Json(json!({ "id": user.id, "username": user.username, "two_factor": user.totp_secret.is_some() })))
}

/// 改密与 TOTP 管理之前重新输入密码，返回 `{"confirmation": ..}`，客户端把它放进请求头 `x-password-confirmation`。
pub(crate) async fn confirm_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<Json<Value>, AppErr> {
    let identity = ctx.require_identity().await?;
    let confirmation = ctx.accounts()?.confirm_password(&identity, form.password).await?;
    Ok(Json(json!({ "confirmation": confirmation })))
}

/// 改密同时换安全戳，这个账户的旧 token 全部失效，返回给当前客户端的新 token。
pub(crate) async fn change_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.change_password(&ctx.require_identity().await?, form.password).await?;
    token(&ctx, principal).await
}

/// 返回 `{setup, secret, uri}`，客户端用 `uri` 生成二维码。
pub(crate) async fn begin_totp(ctx: AppCtx) -> Result<Json<TotpEnrollment>, AppErr> {
    let identity = ctx.require_identity().await?;
    let accounts = ctx.accounts()?;
    let user = accounts.current(&identity).await?;
    Ok(Json(ctx.totp_setup()?.begin(&accounts, &identity, "Books API", &user.username).await?))
}

/// 用验证器 App 的第一个码确认，返回只给这一次的恢复码。
pub(crate) async fn confirm_totp(ctx: AppCtx, Json(form): Json<EnableTotp>) -> Result<Json<Vec<String>>, AppErr> {
    let identity = ctx.require_identity().await?;
    let codes = ctx.totp_setup()?.confirm(&ctx.accounts()?, &identity, &form.setup, &form.code).await?;
    Ok(Json(codes))
}

pub(crate) async fn recovery_codes(ctx: AppCtx) -> Result<Json<Vec<String>>, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(Json(ctx.totp_setup()?.regenerate_recovery_codes(&ctx.accounts()?, &identity).await?))
}

pub(crate) async fn disable_totp(ctx: AppCtx) -> Result<(), AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.totp_setup()?.disable(&ctx.accounts()?, &identity).await
}

pub(crate) async fn logout(ctx: AppCtx) -> Result<(), AppErr> {
    let identity = ctx.require_identity().await?;
    ctx.auth_sessions()?.revoke_current(&identity).await?;
    Ok(())
}

pub(crate) async fn delete_me(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    ctx.accounts()?.delete(&ctx.require_identity().await?).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

`src/main.rs` 完整内容是：

```rust
mod accounts;

use kxed::plugins::auth::{require_recent_auth, AuthPlugin};
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use std::time::Duration;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

/// 方法、路径、参数与响应只写在这里，`router.api` 按它挂路由并写进文档。
#[utoipa::path(get, path = "/books", params(PageQuery), responses(
    (status = 200, body = Collection<String>),
    (status = 400, body = AppErr),
))]
async fn books(page: PageQuery) -> Result<Collection<String>, AppErr> {
    let rows = BOOKS
        .iter()
        .skip(page.offset() as usize)
        .take(page.per_page() as usize)
        .map(|title| (*title).to_owned())
        .collect();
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

`with_accounts()` 在启动时建 `kxed_users` 与恢复码表，handler 用 `ctx.accounts()?` 取账户表，每次认证都核对账户：改密或停用后，旧 token 立即失效。`accounts.sqlite` 及其 `-wal`、`-shm` 文件加进 `.gitignore`。

改密与 TOTP 管理的流程是：`POST /me/confirm-password` 拿确认 token，再带着请求头 `x-password-confirmation` 调 `PUT /me/password`，响应里是新 token；启用 TOTP 先 `POST /me/two-factor` 取二维码，再把验证器 App 的第一个码交给 `POST /me/two-factor/confirm`，之后登录得到 `two_factor`，第二步调 `/login/two-factor`。`POST /logout` 只撤销当前 token；删除账户、停用 TOTP 与换恢复码同样先拿确认 token。

业务表经外键引用账户时，删除返回 409 `account_referenced` 且账户不动：先删引用它的行，或在自己的事务里依次删业务行与 `ctx.accounts()?.delete_within(&txn, &identity)`，两边一起提交；它与 `delete` 一样收身份，身份属于别的 guard 时 401。事务与 Task 的 `.within` 同一写法，用 `ctx.db()?.begin_write().await?` 开；开在别的库上返回 500 `account_transaction_wrong_database`。

改密为什么要先拿确认 token、它多久有效见 [确认密码与两步验证设置](13-auth.md#确认密码与两步验证设置)；challenge 的有效期与失效条件见 [auth README 的 JSON 两步登录](../../plugins/auth/README.md#json-两步登录)；停用 TOTP 与重新生成恢复码见 [auth README 的 JSON 应用的 TOTP 管理](../../plugins/auth/README.md#json-应用的-totp-管理)。

## 验证账户

两步登录的 challenge、确认 token 与落库的 TOTP 密钥都用 `app.key`，没配时启动失败。先生成一把写进 `app` 配置，再启动进程：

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

预期输出依次是：注册成功、只差大小写的重复用户名、过短的密码、错误密码；正确密码登录后 `/me` 读到规整成小写的用户名；退出登录后同一个 token 读 `/me` 得到 401；重新登录、确认密码后删除账户得到 204，这个 token 随即 401：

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

用户名做 NFKC 规整、转小写并去掉首尾空白后存储与比较：只差大小写或全角半角的名字是同一个账户，只差重音的是两个账户；为空、超过 191 个字符、含控制字符、双向控制符或零宽字符时 422 `username_invalid`。密码至少 12 个字符（`MIN_PASSWORD_CHARS`），过短 422 `password_too_short`。

登录的用户名不存在、密码错误与账户停用都返回 401 `invalid_credentials`。尝试另按用户名加来源地址计 `LOGIN_QUOTA`，每分钟补 5 次、最多连续 5 次，超出 429 `rate_limited`，登录成功清零，与 `security.toml` 的分档叠加。一个地址连错锁不住账户，用户换个地址照常登录；不存在的用户名在每个地址共用一份这样的额度。每次登录在查库之前还先占一次地址的 `SOURCE_QUOTA`，一个地址 60 秒内没成功的尝试满 20 次后查库之前就 429，并发请求也越不过这个数，登录成功退回占的这一次。账户维度的计数与剩余风险见 [auth README 的 SeaORM 账户表](../../plugins/auth/README.md#seaorm-账户表)。

用户忘记密码或丢了验证器时，运维用 `./app auth user password <username>` 与 `./app auth totp reset <username>` 恢复；关了注册入口时用 `./app auth user create <username>` 建账户，见 [运维命令](09-commands.md#内建命令)；测试里造账户与改密、TOTP 的其余细节见 [auth README 的 SeaORM 账户表](../../plugins/auth/README.md#seaorm-账户表)。

## 参考

- [openapi README](../../plugins/openapi/README.md)：配置键、框架类型的 schema 与 `with_document` 并入安全方案
- [SPEC 能力边界](../SPEC.md#11-能力边界)：JSON 列表分页的字段与游标格式
- [HTTP 路由](02-http.md)：handler、路由分组与 `AppErr`
- [auth README 的 SeaORM 账户表](../../plugins/auth/README.md#seaorm-账户表)：账户表的列、错误码、改密与 TOTP 管理
