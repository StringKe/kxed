# Authentication: login and protected routes

This page adds a login endpoint: after the user name and password check out it issues a revocable token, `/me` accepts only requests carrying that token, and `/me/logout` revokes it.

## Write the code

Create `Cargo.toml` with the `auth` feature:

```toml
[package]
name = "guide-auth"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["auth"] }
```

`auth.default_policy` defaults to `required`: every path not listed in `auth.anonymous_paths` requires an identity. This page makes anonymous the default and lists only paths starting with `/me` as requiring login.

Create `config/auth.toml`:

```toml
default_policy = "anonymous"
required_paths = ["/me"]
```

Create `src/auth.rs`:

```rust
use kxed::axum::http::StatusCode;
use kxed::plugins::auth::{
    AuthFuture, AuthPrincipal, AuthSessionValidator, AuthSessions, LoginOptions,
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
    fn valid<'a>(&'a self, session: &'a StoredAuthSession) -> AuthFuture<'a, bool> {
        Box::pin(async move {
            Ok(ACCOUNTS
                .iter()
                .any(|account| account.id == session.principal.subject))
        })
    }
}

#[derive(Deserialize)]
pub(crate) struct Login {
    name: String,
    password: String,
}

pub(crate) async fn login(ctx: AppCtx, Json(login): Json<Login>) -> Result<String, AppErr> {
    let Some(account) = ACCOUNTS.iter().find(|account| account.name == login.name) else {
        return Err(rejected());
    };
    let verifier = ctx.require_state::<PasswordVerifier>()?;
    let matched = verifier
        .verify(
            kxed::SecretString::from(login.password),
            account.password_hash.to_owned(),
        )
        .await?;
    if !matched {
        return Err(rejected());
    }
    let issued = sessions(&ctx)?
        .issue_token(AuthPrincipal::new(account.id), LoginOptions::default())
        .await?;
    Ok(issued.token.expose_secret().to_owned())
}

pub(crate) async fn me(ctx: AppCtx) -> Result<String, AppErr> {
    let identity = ctx.identity().ok_or_else(rejected)?;
    Ok(format!("{}\n", identity.subject()))
}

pub(crate) async fn logout(ctx: AppCtx) -> Result<StatusCode, AppErr> {
    let identity = ctx.identity().ok_or_else(rejected)?;
    sessions(&ctx)?.revoke_current(&identity).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn sessions(ctx: &AppCtx) -> Result<Arc<AuthSessions>, AppErr> {
    ctx.require_state::<AuthSessions>()
}

/// An unknown user name and a wrong password get the same answer, so the response does not reveal which names exist.
fn rejected() -> AppErr {
    AppErr::new(StatusCode::UNAUTHORIZED, "invalid credentials")
}
```

`src/main.rs`:

```rust
mod auth;

use kxed::plugins::auth::{AuthPlugin, MemoryAuthStore};
use kxed::prelude::*;
use std::sync::Arc;

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(AuthPlugin::new().with_store(
            Arc::new(MemoryAuthStore::new(1024)?),
            Arc::new(auth::Accounts),
        ))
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

`MemoryAuthStore` keeps token records in process memory and suits a single process; at N>1 every process keeps its own copy, and a token issued on A is unknown on B, so switch to `SqlAuthStore` (feature `auth-sqlite`, `auth-postgres` or `auth-mysql`) pointing at a shared database. When started with `fabric.seeds` and `auth` is not listed in `fabric.allow_process_local`, `AuthPlugin` refuses to start.

## Reference

- [`AUTH.md`](../../AUTH.md): browser cookie login, the boundary between JWT and stateful tokens, and the revocation contract
- [Audit fields](../../AUDIT.md): actor ids and `audit.actor_id_type`
- [fly-tenant example](../../../examples/fly-tenant/README.md): a multi-tenant back office with password plus TOTP login
