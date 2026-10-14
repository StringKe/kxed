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

每次尝试的期限不超过 handler 剩余的 `server.http.handler_timeout`，Task 里不超过 Task 的期限。失败经 `?` 转成 `AppErr`，连接失败与上游 503、429 转 503，超时转 504，上游其余 5xx、4xx 转 502；`retry` 按 [重试与错误分类](04-tasks.md#重试与错误分类) 只重发可重发的结局。测试把 `HttpFake::new().route(..)` 经 `App::provide` 交给应用，分类表、`Retry-After`、配置键与断言见 [http-client README](../../plugins/http-client/README.md)。重定向只在同一 origin 内跟随，URL 来自用户输入时的防护见 http-client README「重定向与 SSRF」。

## 用户账户与登录

给这个 API 加上注册、登录与两步验证，用户表由框架建好，对应 Laravel Fortify。features 加上 `auth` 与 `seaorm-sqlite`，`Cargo.toml` 完整内容是：

```toml
[package]
name = "guide-api"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["openapi", "auth", "seaorm-sqlite"] }
```

新建 `config/database.toml`，账户存在这个库里：

```toml
url = "sqlite://accounts.sqlite?mode=rwc"
```

新建 `config/auth.toml`，图书列表与文档保持公开，只有 `/me` 要求登录：

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

新建 `src/accounts.rs`：

```rust
use kxed::config::SecretString;
use kxed::plugins::auth::{AccountLogin, LoginOptions, SeaOrmAccounts};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

#[derive(Deserialize)]
pub(crate) struct Credentials {
    username: String,
    password: String,
}

#[derive(Deserialize)]
pub(crate) struct SecondFactor {
    challenge: String,
    code: String,
}

/// 注册即登录，返回 `{"token": ..}`。
pub(crate) async fn register(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    let accounts = ctx.require_state::<SeaOrmAccounts>()?;
    let password = SecretString::from(form.password);
    let passwords = ctx.passwords()?;
    let principal = accounts.register(&passwords, &form.username, password).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(Json(json!({ "token": issued.token.expose_secret() })))
}

/// 启用了 TOTP 的账户只拿到 `two_factor`，带着它与验证器 App 的码再调 `/login/two-factor`。
pub(crate) async fn login(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    let accounts = ctx.require_state::<SeaOrmAccounts>()?;
    let password = SecretString::from(form.password);
    let passwords = ctx.passwords()?;
    let reply = match accounts.login(&passwords, &form.username, password).await? {
        AccountLogin::Authenticated(principal) => {
            let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
            json!({ "token": issued.token.expose_secret() })
        }
        AccountLogin::TwoFactor(principal) => json!({ "two_factor": ctx.two_factor_login()?.challenge(&principal)? }),
    };
    Ok(Json(reply))
}

pub(crate) async fn two_factor(ctx: AppCtx, Json(form): Json<SecondFactor>) -> Result<Json<Value>, AppErr> {
    let accounts = ctx.require_state::<SeaOrmAccounts>()?;
    let pending = ctx.two_factor_login()?.open(&form.challenge)?;
    let principal = pending.verify(&*accounts, &form.code).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(Json(json!({ "token": issued.token.expose_secret() })))
}

pub(crate) async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.require_identity().await?;
    let accounts = ctx.require_state::<SeaOrmAccounts>()?;
    let user = accounts.find(identity.subject()).await?.ok_or_else(AppErr::unauthorized)?;
    Ok(format!("{}\n", user.username))
}
```

`src/main.rs` 完整内容是：

```rust
mod accounts;

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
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
        .plugin(SeaOrmPlugin::new())
        .plugin(AuthPlugin::new().with_accounts())
        .routes(|router| {
            router.api(routes!(books));
            router
                .route("/register", post(accounts::register))
                .route("/login", post(accounts::login))
                .route("/login/two-factor", post(accounts::two_factor))
                .route("/me", get(accounts::me));
        })
        .run()
        .await
}
```

`with_accounts()` 在启动时建 `kxed_users` 与恢复码表，把 `SeaOrmAccounts` 放进 state，并在每次认证时核对账户：改密或停用后，旧 token 立即失效。`accounts.sqlite` 及其 `-wal`、`-shm` 文件加进 `.gitignore`。

注册的用户名已被占用返回 409 `username_taken`，密码短于 8 个字符返回 422 `password_too_short`；登录的用户名不存在、密码错误与账户停用都返回 401 `invalid_credentials`。

两步登录的 challenge 用 `app.key` 签名，配置方法见 [签名 URL、加密与 webhook](18-signing-webhooks.md)。用户自己启用 TOTP、改密与停用见 [auth README 的 SeaORM 账户表](../../plugins/auth/README.md#seaorm-账户表)；`/register` 与 `/login` 按来源限速的写法见 [认证教程](13-auth.md)。

## 参考

- [openapi README](../../plugins/openapi/README.md)：配置键、框架类型的 schema 与 `with_document` 并入安全方案
- [SPEC 能力边界](../SPEC.md#11-能力边界)：JSON 列表分页的字段与游标格式
- [HTTP 路由](02-http.md)：handler、路由分组与 `AppErr`
- [auth README 的 SeaORM 账户表](../../plugins/auth/README.md#seaorm-账户表)：账户表的列、错误码、改密与 TOTP 管理
