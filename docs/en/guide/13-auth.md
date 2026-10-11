# Authentication: login and protected routes

This page adds a login endpoint: after the user name and password check out it issues a revocable token, `/me` accepts only requests carrying that token, and `/me/logout` revokes it.

## Write the code

Create `Cargo.toml` with the `auth` and `security` features:

```toml
[package]
name = "guide-auth"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["auth", "security"] }
```

`auth.default_policy` defaults to `required`: every path not listed in `auth.anonymous_paths` requires an identity. This page makes anonymous the default and lists only paths starting with `/me` as requiring login.

Create `config/auth.toml`:

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

The login endpoint has to slow down password guessing. `SecurityPlugin` counts by source address before authentication, and `rate_limit.routes` adds a tier for `/login`: each source regains 5 requests per minute and may send at most 5 in a row; beyond that it gets 429. The rate can also be written as `requests_per_second` or `requests_per_hour`; each tier writes exactly one of them.

Create `config/security.toml`:

```toml
[[rate_limit.routes]]
path_prefix = "/login"
requests_per_minute = 5
burst = 5
```

Create `src/auth.rs`:

```rust
use kxed::config::SecretString;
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

/// Demo account table; the password is `correct horse battery`. A real application keeps accounts and Argon2id hashes in its database.
const ACCOUNTS: [Account; 1] = [Account {
    id: "1",
    name: "alice",
    password_hash: "$argon2id$v=19$m=19456,t=2,p=1$mJfhhg2fcfZQEdxdBPkEWg$KVeOODDsOGTKIEa8avz/Q0fvdUhm+Yc5+gHIYc1ZpRw",
}];

/// Asked on every token authentication: once an account is deleted, the tokens it was issued stop working.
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
    let issued = sessions(&ctx)?
        .issue_token(AuthPrincipal::new(account.id), LoginOptions::default())
        .await?;
    Ok(issued.token.expose_secret().to_owned())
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

/// An unknown user name and a wrong password get the same answer, so the response does not reveal which names exist.
fn rejected() -> AppErr {
    AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials").with_code("invalid_credentials")
}
```

`src/main.rs`:

```rust
mod auth;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::plugins::security::SecurityPlugin;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(SecurityPlugin::new())
        .plugin(AuthPlugin::new().with_store(MemoryAuthStore::new(1024)?, auth::Accounts))
        .routes(|router| {
            router
                .route("/login", post(auth::login))
                .route("/me", get(auth::me))
                .route("/me/logout", post(auth::logout));
        })
        .run()
        .await
}
```

`AuthPlugin` does three things: it recognizes the token in the `Authorization: Bearer` header and puts the identity into the request, rejects requests without an identity according to the path policy, and publishes `AuthSessions`, which issues and revokes tokens.

The account table and password hashes belong to the application: the plugin only provides `PasswordVerifier` to check Argon2id hashes, and on every authentication calls the `AuthSessionValidator` the application implements to confirm the account is still valid, so deleting an account invalidates its tokens immediately.

`login` passes a missing account to `verify_or_placeholder` as `None`: the plugin runs one Argon2id computation of the same cost with the parameters of the most recently verified real hash and returns false, so the application keeps no placeholder hash of its own. It answers unknown names with the same 401 as a wrong password: neither the response, the latency nor the 503 when verification slots are full reveals which names exist. The exception is the time before the first real verification in the process: the placeholder then runs with the Argon2 default parameters, so if the application uses higher hash parameters the two cases take different time.

`me` and `logout` take the identity with `ctx.require_identity().await?`: without an identity it returns 401 `unauthorized` with `WWW-Authenticate`, and when the authentication store is temporarily unavailable it returns 503 `authentication_unavailable` with `Retry-After`, so a client does not drop its sign-in because of a store outage. `rejected()` is only for failed logins.

The user name in a login form comes from an unauthenticated request, so do not use it as a `RateLimiter` key; an attacker could fill the counter table by rotating names, as explained in [per-subject limits inside handlers](../../../plugins/security/README.md#handler-内按主体限流). Per-source tiers and cluster-wide counting are covered in [source keys and rate limits](../../../plugins/security/README.md#来源-key-与限流). Fly account login counts failures per (user name, source), per source and per account, a complete approach to follow; see [`SECURITY.md`](../../../SECURITY.md).

## Verification

```bash exec
curl --silent --output /dev/null --write-out '%{http_code}\n' http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -H 'content-type: application/json' -d '{"name":"alice","password":"wrong"}' http://127.0.0.1:8080/login
TOKEN=$(curl --fail --silent -H 'content-type: application/json' -d '{"name":"alice","password":"correct horse battery"}' http://127.0.0.1:8080/login)
curl --fail -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me/logout
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $TOKEN" http://127.0.0.1:8080/me
```

Expected output, in order: not signed in, wrong password, the subject read after login, revocation succeeded, and the same token after revocation:

```text output
401
401
1
204
401
```

## Generating password hashes

The password hash in the code was generated beforehand. Generate your own with `kxed::plugins::auth::argon2`, re-exported by the facade: import `Argon2` and `PasswordHasher` and call `Argon2::default().hash_password(password.as_bytes())?.to_string()`; the default parameters are the `m=19456,t=2,p=1` in the hash, and a new random salt is generated every time.

## Account ids and token storage

Account ids are numeric text such as `"1"`: the token subject is also the actor id in audit columns, and `audit.actor_id_type` defaults to `bigint`.

`MemoryAuthStore` keeps token records in process memory and suits a single process; at N>1 every process keeps its own copy, and a token issued on A is unknown on B, so the records have to live in a shared database: replace `with_store(..)` with `with_database(auth::Accounts)` (add the feature `seaorm-postgres`, which also turns on the PostgreSQL authentication store; MySQL and TiDB use `seaorm-mysql`) and also register a `SeaOrmPlugin` connected to that database (this chapter's example does not register one); `AuthPlugin` creates the tables at start.

To keep sessions in the same database, add the feature `session` (together with `seaorm-postgres` it turns on the PostgreSQL session store; MySQL and TiDB get it with `seaorm-mysql`), register `SessionPlugin::new()` and set `session.backend = "database"`.

To manage the connection yourself, hand a `SqlAuthStore` to `with_store`, see the [authentication contract](../../AUTH.md). When started with `fabric.seeds` and `auth` is not listed in `fabric.allow_process_local`, `AuthPlugin` refuses to start.

## Roles and permissions

A check such as "this route needs the admin role" takes two steps: the application tells the framework which roles and permissions each identity has, and the handler then requires one of them.

The source of roles and permissions implements `kxed::access::GuardAccess` and returns `Grants` for an identity, that is, two lists of names for roles and permissions:

<!-- not compiled: shows the shape only; alice, id 1 in the demo account table, is the administrator -->
```rust,ignore
use kxed::access::{AccessError, Grants, GuardAccess};
use kxed::identity::Identity;

pub(crate) struct Roles;

impl GuardAccess for Roles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let admin = identity.subject() == "1";
        Ok(Grants::new(admin.then_some("admin"), ["report.view"])?)
    }
}
```

Register it with `with_access` on `AuthPlugin`. Without it no identity has any role or permission, every check returns 403, and the log carries one `guard has no GuardAccess source` warning:

<!-- not compiled: shows the shape only; it extends the AuthPlugin in this chapter's main.rs -->
```rust,ignore
AuthPlugin::new().with_store(MemoryAuthStore::new(1024)?, auth::Accounts).with_access(auth::Roles)
```

To check one item in a handler write `ctx.require_role("admin").await?`. To check several, take `grants()` once and check each item locally, so the source is called once. A missing one returns 403 `forbidden`, and a request without a sign-in returns 401:

<!-- not compiled: shows the shape only; register the route in this chapter's routes closure -->
```rust,ignore
async fn reports(ctx: AppCtx) -> Result<String, AppErr> {
    let grants = ctx.grants().await?;
    grants.require_role("admin")?;
    grants.require_permission("report.view")?;
    Ok("reports\n".to_owned())
}
```

A WebSocket handler writes the same `socket.require_role("admin").await?`. Every check on the connection checks the identity against its authentication record again and records activity, so after a sign-out or revocation following the upgrade the next check returns 401. A client that only uses the WebSocket extends the session idle limit (30 minutes by default) through these checks, so check while handling messages. `require_identity` reads the authentication store once, `grants` and `require_*` also call `GuardAccess` once, and a token identity reads its record once more inside that call; when messages are dense, check on a time interval, for example only when more than 1 second has passed since the last check, with the cost described in [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动).

The `&TaskCtx` of a durable subscriber, Tasks, Residents and `#[dispatch]` functions can call the same methods, but they carry no request of the caller and always return 401, so authorize in the caller's handler.

Every `grants()` or `require_*` calls the source once; add a cache inside the source when it queries a database. Permissions accept wildcards: `*` covers every permission, and `report.*` covers `report.view`. Status codes on a source failure and the naming rules are in [roles and permissions in the authentication contract](../../AUTH.md#角色与权限); to judge by URL policies in one place use authz, see [Authorization](14-http-extras.md#authorization). Which authorization entry to use when is in [the authorization entry table](../../AUTH.md#授权入口对照).

## Reference

- [`AUTH.md`](../../AUTH.md): browser cookie login, the boundary between JWT and stateful tokens, and the revocation contract
- [Audit fields](../../AUDIT.md): actor ids and `audit.actor_id_type`
- [fly-tenant example](../../../examples/fly-tenant/README.md): a multi-tenant back office with password plus TOTP login
