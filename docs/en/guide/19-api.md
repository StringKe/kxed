# JSON API: paginated lists and OpenAPI documents

This page writes a paginated book list endpoint whose single route registration also produces an OpenAPI document.

## Write the code

Create `Cargo.toml` with the `openapi` feature turned on:

```toml
[package]
name = "guide-api"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["openapi"] }
```

The document title comes from the configuration `openapi.title`.

Create `config/openapi.toml`:

```toml
title = "Books API"
```

Create `src/main.rs`:

```rust
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::prelude::*;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

/// The method, path, parameters and responses are written only here; `router.api` mounts the route and documents it from this.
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

`router.api(routes!(books))` reads the method and path written in `#[utoipa::path]`, mounts the route and adds it to the document; `OpenApiPlugin` serves the whole document at `/openapi.json`.

## Verification

Read page 2 with 2 books per page, pass an out-of-range `per_page`, and finally pick the title and the path out of the document:

```bash exec
curl --fail --silent 'http://127.0.0.1:8080/books?page=2&per_page=2'; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/books?per_page=500'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"title":"Books API"'
curl --fail --silent http://127.0.0.1:8080/openapi.json | grep -o '"/books"'
```

Expected output:

```text output
{"data":["Emma","Ulysses"],"meta":{"page":2,"per_page":2,"total":5,"last_page":3},"links":{"first":"/books?per_page=2&page=1","last":"/books?per_page=2&page=3","prev":"/books?per_page=2&page=1","next":"/books?per_page=2&page=3"}}
400
"title":"Books API"
"/books"
```

## List pagination

A list endpoint takes `PageQuery` (`?page=2&per_page=20`) and returns `Collection::paged(rows, total, &page)`; the query offset is `page.offset()`. `per_page` defaults to 15 with a maximum of 100; out-of-range or non-integer values are 400 `invalid_page`, with the response field `parameter` naming the parameter. A page past the last one returns empty `data`.

The response is `{data, meta, links}`, and the page links keep the other query parameters of the request. For large tables or infinite scroll use `CursorQuery` (`?after=<cursor>&limit=20`) with `Collection::cursored`. Fields and the cursor format are in [JSON list pagination in the SPEC scope](../../SPEC.md#11-能力边界); querying one page from a database is `index` in [Relational database](16-database.md#crud-and-pagination), which ends with `.paginate_json(&*db, &page)` to count the total and then fetch the page; when the data is not in SQL, write `Collection::paged` by hand, as `GET /reports` in [full-backend](../../../examples/full-backend/README.md#分页列表对象级授权与出站-http) does.

## OpenAPI documents

The method and path of a route are written in `#[utoipa::path]`, and the route table only says `router.api(routes!(..))` instead of a separate `.route(path, get(h))`, so the two cannot drift apart. API routes registered inside `router.group("/v1", ..)` carry `/v1` in the document path as well, and `./app routes` lists them as usual.

One `routes!` holds only handlers of the same path, for example `routes!(show, update, destroy)`; handlers on different paths go into two separate `router.api(..)` calls, and putting them into one `routes!` fails startup. `PageQuery`, `CursorQuery`, `Collection<T>` and `AppErr` carry their own schemas; business structs add `#[derive(utoipa::ToSchema)]`, with `utoipa` imported through `kxed::plugins::openapi::utoipa` as on this page rather than as a direct dependency, as the [openapi README](../../../plugins/openapi/README.md) shows; every HTTP route of full-backend is a fuller runnable version.

The Scalar reference page is mounted only when `openapi.docs_path` is set. With `AuthPlugin` registered, the document path must be listed in `auth.anonymous_paths` to be readable without signing in.

## Calling third-party HTTP APIs

Turn on the facade feature `http-client` and register `HttpClientPlugin::new()`. The prelude imports `AppCtxHttp` anonymously, so handlers, Tasks and durable subscribers call third-party APIs through `ctx.http()?`:

<!-- not compiled: needs the http-client feature; the complete usage is in the http-client README -->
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

Each attempt is bounded by the time the handler has left under `server.http.handler_timeout`, and inside a Task by the Task deadline. A failure converts into `AppErr` through `?`: a failed connection or an upstream 503 or 429 becomes 503, a timeout becomes 504, other upstream 5xx and 4xx become 502; `retry` resends only what [retries and error classes](04-tasks.md#retries-and-error-classes) allows. Tests hand `HttpFake::new().route(..)` to the app through `App::provide`; the classes, `Retry-After`, config keys and assertions are in the [http-client README](../../../plugins/http-client/README.md). Redirects are followed only within the same origin; for URLs that come from user input see "重定向与 SSRF" in the http-client README.

## User accounts and sign-in

Add registration, sign-in and two-factor sign-in to this API; the framework creates the users table, as Laravel Fortify does. Add `auth` and `seaorm-sqlite` to the features; the complete `Cargo.toml` is:

```toml
[package]
name = "guide-api"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["openapi", "auth", "seaorm-sqlite"] }
```

Create `config/database.toml`; the accounts live in this database:

```toml
url = "sqlite://accounts.sqlite?mode=rwc"
```

Create `config/auth.toml`; the book list and the document stay public and only `/me` requires sign-in:

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

Create `src/accounts.rs`:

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

/// Registering also signs in and returns `{"token": ..}`.
pub(crate) async fn register(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    let accounts = ctx.require_state::<SeaOrmAccounts>()?;
    let password = SecretString::from(form.password);
    let passwords = ctx.passwords()?;
    let principal = accounts.register(&passwords, &form.username, password).await?;
    let issued = ctx.auth_sessions()?.issue_token(principal, LoginOptions::default()).await?;
    Ok(Json(json!({ "token": issued.token.expose_secret() })))
}

/// An account with TOTP gets only `two_factor`; the client sends it with the authenticator code to `/login/two-factor`.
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

The complete `src/main.rs` is:

```rust
mod accounts;

use kxed::plugins::auth::AuthPlugin;
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::prelude::*;

const BOOKS: [&str; 5] = ["Beloved", "Dune", "Emma", "Ulysses", "Walden"];

/// The method, path, parameters and responses are written only here; `router.api` mounts the route and documents it from this.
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

At startup `with_accounts()` creates `kxed_users` and the recovery code table, puts `SeaOrmAccounts` into state and checks the account on every authentication: after a password change or a disable, old tokens stop working. Add `accounts.sqlite` and its `-wal` and `-shm` files to `.gitignore`.

A taken username on registration returns 409 `username_taken` and a password shorter than 8 characters returns 422 `password_too_short`; on sign-in an unknown username, a wrong password and a disabled account all return 401 `invalid_credentials`.

The two-factor challenge is signed with `app.key`, configured as in [Signed URLs, encryption and webhooks](18-signing-webhooks.md). Self-service TOTP setup, password changes and disabling are in [SeaORM 账户表 in the auth README](../../../plugins/auth/README.md#seaorm-账户表); rate limiting `/register` and `/login` by source is in the [authentication guide](13-auth.md).

## Reference

- [openapi README](../../../plugins/openapi/README.md): config keys, the schemas of framework types and merging security schemes with `with_document`
- [SPEC scope](../../SPEC.md#11-能力边界): the fields and cursor format of JSON list pagination
- [HTTP routes](02-http.md): handlers, route groups and `AppErr`
- [SeaORM 账户表 in the auth README](../../../plugins/auth/README.md#seaorm-账户表): the columns of the accounts table, error codes, password changes and TOTP management
