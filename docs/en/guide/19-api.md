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

Each attempt is bounded by the time the handler has left under `server.http.handler_timeout`, and inside a Task by the Task deadline. A failure converts into `AppErr` through `?`: a failed connection or an upstream 503 or 429 becomes 503, a timeout becomes 504, other upstream 5xx and 4xx become 502; `retry` resends only what [retries and error classes](04-tasks.md#retries-and-error-classes) allows. Tests hand `HttpFake::new().route(..)` to the app through `App::provide`; the classes, `Retry-After`, config keys and assertions are in the [http-client README](../../../plugins/http-client/README.md).

Redirects are followed only within the same origin; send URLs that come from user input through `ctx.http()?.only_public_targets()`, which rejects loopback, private and cloud metadata addresses before connecting, see "重定向与 SSRF" in the http-client README.

## User accounts and sign-in

Add registration, sign-in, password changes and two-factor sign-in to this API; the framework creates the users table, as Laravel Fortify does. Add `auth`, `seaorm-sqlite` and `security` to the features; the complete `Cargo.toml` is:

```toml
[package]
name = "guide-api"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["openapi", "auth", "seaorm-sqlite", "security"] }
```

Create `config/database.toml`; the accounts live in this database:

```toml
url = "sqlite://accounts.sqlite?mode=rwc"
```

Create `config/auth.toml`; the book list and the document stay public and only `/me` and `/logout` require sign-in:

```toml
default_policy = "anonymous"
required_paths = ["/me", "/logout"]
```

`/login` and `/register` need no identity and are rate limited by source: each source regains 5 attempts per minute, at most 5 in a row. Tiers match the longest prefix, so the second step `/login/two-factor` also falls under the `/login` tier, and a complete sign-in of a user with TOTP uses 2 attempts; give `/login/two-factor` its own tier to count it separately. Create `config/security.toml`:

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

Create `src/accounts.rs`:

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

/// Registering also signs in and returns `{"token": ..}`.
pub(crate) async fn register(ctx: AppCtx, Json(form): Json<Credentials>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.register(&form.username, form.password).await?;
    token(&ctx, principal).await
}

/// An account with TOTP gets only `two_factor`; the client sends it with the authenticator code to `/login/two-factor`.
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

/// Re-enter the password before a password change or TOTP management; returns `{"confirmation": ..}`, which the client puts in the `x-password-confirmation` header.
pub(crate) async fn confirm_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<Json<Value>, AppErr> {
    let identity = ctx.require_identity().await?;
    let confirmation = ctx.accounts()?.confirm_password(&identity, form.password).await?;
    Ok(Json(json!({ "confirmation": confirmation })))
}

/// A password change also replaces the security stamp: every older token of the account ends, and the current client gets a new one.
pub(crate) async fn change_password(ctx: AppCtx, Json(form): Json<Password>) -> Result<Json<Value>, AppErr> {
    let principal = ctx.accounts()?.change_password(&ctx.require_identity().await?, form.password).await?;
    token(&ctx, principal).await
}

/// Returns `{setup, secret, uri}`; the client renders `uri` as a QR code.
pub(crate) async fn begin_totp(ctx: AppCtx) -> Result<Json<TotpEnrollment>, AppErr> {
    let identity = ctx.require_identity().await?;
    let accounts = ctx.accounts()?;
    let user = accounts.current(&identity).await?;
    Ok(Json(ctx.totp_setup()?.begin(&accounts, &identity, "Books API", &user.username).await?))
}

/// Confirms with the first code of the authenticator app and returns the recovery codes, shown only this once.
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

The complete `src/main.rs` is:

```rust
mod accounts;

use kxed::plugins::auth::{require_recent_auth, AuthPlugin};
use kxed::plugins::openapi::{routes, utoipa, OpenApiPlugin};
use kxed::plugins::seaorm::SeaOrmPlugin;
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;
use std::time::Duration;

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

At startup `with_accounts()` creates `kxed_users` and the recovery code table; handlers take the accounts table with `ctx.accounts()?`, and every authentication checks the account: after a password change or a disable, old tokens stop working. Add `accounts.sqlite` and its `-wal` and `-shm` files to `.gitignore`.

Password changes and TOTP management run like this: `POST /me/confirm-password` returns a confirmation token, then `PUT /me/password` with the `x-password-confirmation` header returns a new token. To enable TOTP, `POST /me/two-factor` returns the QR code data and `POST /me/two-factor/confirm` takes the first code of the authenticator app; after that sign-in returns `two_factor`, and the second step calls `/login/two-factor`. `POST /logout` revokes only the current token; deleting the account, turning TOTP off and replacing the recovery codes need a confirmation token first as well.

When your tables reference the account through a foreign key, the delete returns 409 `account_referenced` and the account stays: delete the referencing rows first, or in your own transaction delete the business rows and then call `ctx.accounts()?.delete_within(&txn, &identity)`, so both commit together; like `delete` it takes the identity and returns 401 when the identity belongs to another guard. Open that transaction the same way as for Task's `.within`, with `ctx.db()?.begin_write().await?`; a transaction on another database returns 500 `account_transaction_wrong_database`.

Why a password change needs a confirmation token first and how long it lasts are in [Password confirmation and two-factor setup](13-auth.md#password-confirmation-and-two-factor-setup); the challenge lifetime and when it becomes invalid are in [JSON 两步登录 in the auth README](../../../plugins/auth/README.md#json-两步登录); disabling TOTP and regenerating recovery codes are in [JSON 应用的 TOTP 管理 in the auth README](../../../plugins/auth/README.md#json-应用的-totp-管理).

## Verify the accounts

The two-factor challenge, the confirmation token and the stored TOTP secrets all use `app.key`, and startup fails without it. Generate one into the `app` config first, then start the process:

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

Expected output, in order: a successful registration, a duplicate username that differs only in case, a short password and a wrong password; after signing in with the right password `/me` reads the username normalized to lowercase; after a sign-out the same token gets 401 on `/me`; after signing in again and confirming the password, deleting the account returns 204 and that token gets 401 at once:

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

Usernames are NFKC-normalized, lowercased and trimmed before they are stored and compared: names that differ only in case or in full-width and half-width forms are one account, names that differ in accents are two; an empty one, one longer than 191 characters or one with control characters, bidirectional controls or zero-width characters returns 422 `username_invalid`. Passwords need at least 12 characters (`MIN_PASSWORD_CHARS`); a shorter one returns 422 `password_too_short`.

On sign-in an unknown username, a wrong password and a disabled account all return 401 `invalid_credentials`. Attempts are also counted per username and source address under `LOGIN_QUOTA`, which regains 5 attempts per minute with at most 5 in a row, returns 429 `rate_limited` beyond that and resets on a successful sign-in, on top of the tiers in `security.toml`. Mistakes from one address do not lock the account: the user can still sign in from another address. Attempts on unknown usernames share one such quota per address. Every sign-in also takes one attempt from the address's `SOURCE_QUOTA` before the lookup: an address with 20 unsuccessful attempts within 60 seconds gets 429 before the lookup, concurrent requests cannot exceed that number, and a successful sign-in returns the attempt it took. The account-wide count and the remaining risks are in [SeaORM 账户表 in the auth README](../../../plugins/auth/README.md#seaorm-账户表).

When a user forgets the password or loses the authenticator, an operator recovers the account with `./app auth user password <username>` and `./app auth totp reset <username>`; with registration closed, `./app auth user create <username>` creates an account, see [commands](09-commands.md#built-in-commands); creating accounts in tests and the remaining details of password changes and TOTP are in [SeaORM 账户表 in the auth README](../../../plugins/auth/README.md#seaorm-账户表).

## Reference

- [openapi README](../../../plugins/openapi/README.md): config keys, the schemas of framework types and merging security schemes with `with_document`
- [SPEC scope](../../SPEC.md#11-能力边界): the fields and cursor format of JSON list pagination
- [HTTP routes](02-http.md): handlers, route groups and `AppErr`
- [SeaORM 账户表 in the auth README](../../../plugins/auth/README.md#seaorm-账户表): the columns of the accounts table, error codes, password changes and TOTP management
