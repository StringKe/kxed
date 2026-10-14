# Authentication: login and protected routes

This page adds a login endpoint: after the user name and password check out it issues a revocable token, `/me` accepts only requests carrying that token, `/me/logout` revokes it, and `/me/reports` is for the admin role only.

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

/// Both demo accounts use the password `correct horse battery`. A real application keeps accounts and Argon2id hashes in its database.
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

/// alice is the administrator and both may read reports; a real application reads a role table.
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

`AuthPlugin` does three things: it recognizes the token in the `Authorization: Bearer` header and puts the identity into the request, rejects requests without an identity according to the path policy, and publishes `AuthSessions`, which issues and revokes tokens. A handler takes it with `ctx.auth_sessions()?` and the `PasswordVerifier` with `ctx.passwords()?`.

The account table and password hashes belong to the application: the plugin provides `PasswordVerifier` to hash and check Argon2id passwords, and on every authentication calls the `AuthSessionValidator` the application implements to confirm the account is still valid, so deleting an account invalidates its tokens immediately.

`login` passes a missing account to `verify_or_placeholder` as `None`: the plugin runs one Argon2id computation of the same cost with the parameters of the most recently verified real hash and returns false, so the application keeps no placeholder hash of its own. It answers unknown names with the same 401 as a wrong password: neither the response, the latency nor the 503 when verification slots are full reveals which names exist. The exception is the time before the first real verification in the process: the placeholder then runs with the Argon2 default parameters, so if the application uses higher hash parameters the two cases take different time.

`me` and `logout` take the identity with `ctx.require_identity().await?`: without an identity it returns 401 `unauthorized` with `WWW-Authenticate`, and when the authentication store is temporarily unavailable it returns 503 `authentication_unavailable` with `Retry-After`, so a client does not drop its sign-in because of a store outage. `rejected()` is only for failed logins.

The user name in a login form comes from an unauthenticated request, so do not use it alone as a `RateLimiter` key; an attacker could fill the counter table by rotating names, as explained in [per-subject limits inside handlers](../../../plugins/security/README.md#handler-内按主体限流). Per-source tiers and cluster-wide counting are covered in [source keys and rate limits](../../../plugins/security/README.md#来源-key-与限流). Fly account login counts failures per (user name, source), per source and per account, a complete approach to follow; see [`SECURITY.md`](../../../SECURITY.md).

To lock out repeated login failures, use `peek`, `hit` and `clear` on `RateLimiter`: first `peek(..).await?.ensure_remaining()?`, which turns an exhausted quota into 429; on a wrong password call `hit(&quota, &key, 1)`; on success call `clear(&quota, &key)` to reset the count. Build the key from the user name and the source IP, and give the login path a per-source tier in `security.rate_limit.routes`. The full example is in [per-subject limits inside handlers](../../../plugins/security/README.md#handler-内按主体限流).

## Verification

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

Expected output, in order: not signed in, wrong password, the subject read after login, revocation succeeded, the same token after revocation, bob without the admin role, and the administrator alice:

```text output
401
401
1
204
401
403
reports
```

## Generating password hashes

On sign-up and password change, generate the password hash with `PasswordVerifier::hash`: `ctx.passwords()?.hash(SecretString::from(password)).await?` returns the PHC string with the `auth.password.hash_*` parameters, computed on a managed blocking task. With cookie login (`AuthSessions::login`), pass the login form's "remember me" checkbox as `LoginOptions { remember, ..LoginOptions::default() }`; the auth record and the cookie then last `auth.stateful.remember_lifetime`. Token issuance does not accept it.

## Account ids and token storage

Account ids are numeric text such as `"1"`: the token subject is also the actor id in audit columns, and `audit.actor_id_type` defaults to `bigint`. `MemoryAuthStore` keeps token records in process memory; at N>1 every process keeps its own copy, and a token issued on A is unknown on B, so the records have to live in a shared database: replace `with_store(..)` with `with_database(auth::Accounts)` (add the feature `seaorm-postgres`, which also turns on the PostgreSQL authentication store; MySQL and TiDB use `seaorm-mysql`) and also register a `SeaOrmPlugin` connected to that database; `AuthPlugin` creates the tables at start.

To keep sessions in the same database, add the feature `session` (together with `seaorm-postgres` it turns on the PostgreSQL session store; MySQL and TiDB get it with `seaorm-mysql`), register `SessionPlugin::new()` and set `session.backend = "database"`. To manage the connection yourself, hand a `SqlAuthStore` to `with_store`, see the [authentication contract](../../AUTH.md). When started with `fabric.seeds` and `auth` is not listed in `fabric.allow_process_local`, `AuthPlugin` refuses to start.

## Roles and permissions

A check such as "this route needs the admin role" takes two steps: the application tells the framework which roles and permissions each identity has, and the handler then requires one of them. `Roles` in this chapter's `src/auth.rs` is the source of roles and permissions: it implements `kxed::access::GuardAccess` and returns `Grants` for an identity, that is, two lists of names for roles and permissions; here alice is `admin` and both have `report.view`. `main.rs` registers it with `with_access` on `AuthPlugin`. Without it no identity has any role or permission, every check returns 403, and the log carries one `guard has no GuardAccess source` warning.

The `abilities` of `LoginOptions::default()` is `["*"]`, so the token the login issues carries every role and permission of the account. `abilities` is the upper bound of what the token may use: a token that lists only some permissions works only within them and has no roles, and an explicitly empty list grants nothing, so `/me/reports` answers it with 403. To check one item in a handler write `ctx.require_role("admin").await?`. To check several, take `grants()` once as `reports` does and check each item locally, so the source is called once. A missing one returns 403 `forbidden`, and a request without a sign-in returns 401.

When every route of a group needs the same role or permission, write `.layer(require_role("admin"))` or `.layer(require_permission("report.view"))` (both in the prelude) inside the closure of `group`, and for a single route put it on `get(h).layer(..)`; the full fragment is in [route groups and scoped middleware](02-http.md#route-groups-and-scoped-middleware). The check in the layer is the same as in a handler, it refuses before the request body is parsed, and unmatched paths do not pass through it; the operator endpoints of the [full-backend example](../../../examples/full-backend/src/main.rs) are protected this way.

A WebSocket handler writes the same `socket.require_role("admin").await?`. By default every check on the connection checks the identity again and records activity, so after a sign-out or revocation following the upgrade the next check returns 401; a connection with dense messages sets the interval with `socket.revalidate_every(..)`, written as in [the WebSocket guide](03-websocket.md#ws-methods), and the cost is in [revocation and activity in the authentication contract](../../AUTH.md#撤销与活动).

Every `grants()` or `require_*` calls the source once; add a cache inside the source when it queries a database. Permissions accept wildcards: `*` covers every permission, and `report.*` covers `report.view`. Status codes on a source failure and the naming rules are in [roles and permissions in the authentication contract](../../AUTH.md#角色与权限); to judge by URL policies in one place use authz, see the next section, [Authorization](#authorization). Which authorization entry to use when is in [the authorization entry table](../../AUTH.md#授权入口对照).

## Authorization

Turn on the facade feature `authz` and register `AuthorizationPlugin::new()` after `AuthPlugin`. The `authorization` section denies by default and judges every request at the HTTP layer from `policies` and `grouping`, so handlers need no checks. To judge one path and method on its own, a handler takes `AuthorizationService` with `ctx.authorization()?` and calls `authorize_path`, whose `?` returns 403 `forbidden` on a denial (business objects use the Policy below):

<!-- not compiled: needs the auth and authz features and authentication settings; the complete usage is in the authz README -->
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

Policy syntax, deny overriding allow and the rules for restricted tokens are in the [authz README](../../../plugins/authz/README.md); to check only roles or permissions use `ctx.require_role` and `require_permission` from the previous section.

## Object-level authorization

"Only the author may edit this post" depends on the post itself, which roles and permissions cannot express. Write a Policy for the resource type, register it on `App`, and in the handler load the object first and then authorize:

<!-- not compiled: Post and find_post are business code, and it needs the auth feature and authentication settings -->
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

`Decision::Deny` returns 403, and `Decision::NotFound` returns 404 so the caller does not learn that the object exists. The rules of `gate_before` run before every Policy and take effect when they return `Some`, which suits a global allow such as a super admin. To decide only whether to show a button, write `ctx.can("update", &post).await?`, which gives `false` on refusal. A type without a registered Policy returns 500 `policy_missing`; the full table of decisions and status codes is in [object-level authorization in the authentication contract](../../AUTH.md#对象级授权).

Tasks, Residents, durable subscribers and `#[dispatch]` functions have no request identity, so `require_*` and `authorize` always return 401. The handler turns the current identity into a `TaskIdentity` field with `who.for_task()` and puts it into the Task, and the Task decides on its behalf (Laravel's `Gate::forUser($user)`):

<!-- not compiled: Post and find_post are business code, and it needs the auth feature and authentication settings -->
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

The payload carries the guard, subject, tenant, scheme and metadata; the authentication session is not written, and the Task's decision does not recheck logout or revocation. When the account state at execution time must count, the Task looks the account up again by `who.subject()`. An identity in a request body is one the client claims for itself: `Identity` cannot be deserialized, so a request body type that contains it does not compile, and `TaskIdentity` reads back only while the framework decodes a Task or Resident payload. When a Task struct doubles as a `Json<..>` request body, the request is rejected while decoding, so give the request body its own struct without the identity.

A Livecell page writes `self.app.authorize(viewer, "update", &post).await?`, and a Fly Resource's `access` returns `self.app.record_access(viewer, &post).await` once the record is loaded, so the same Policy is not written twice. Return `AppErr::not_found()` from a handler's not-found branch so a hidden object and a missing one answer identically.

## Encryption and signing

Data the client keeps, such as unsubscribe links, invitation tokens and cart cookies, has to resist tampering or stay unreadable to the client. Configure `app.key` first: generate it with `openssl rand 64 | base64 | tr -d '\n'`, put it in `KXED__APP__KEY`, and give every process in the cluster the same value.

The prelude imports `AppCtxCrypto` anonymously, so any context encrypts and decrypts through `ctx.crypto()?` and signs URLs and tokens through `ctx.signer()?`; `Cookies` is a handler argument, and what it writes becomes `Set-Cookie` on the response:

<!-- not compiled: snippet -->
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

An invalid, altered or expired signature returns 403 `invalid_signature`; `require_signature()` sits on the route, so the handler only sees signed requests. `sign_token` signs without encrypting and the holder can read the payload; content that must stay secret goes through `encrypt_json`. `sign_url` returns a site-relative address by default and an absolute one once `app.url` is set. To rotate, write the new key into `app.key` and move the old one into `app.previous_keys`; what the old key signed still verifies during the transition. The format and rotation steps are in the [crypto README](../../../crates/core/src/crypto/README.md).

The `Cookies::add` family sets `Secure` by default and omits it when `app.url` is an `http://` address; `add_signed` and `add_private` put the `Max-Age` or `Expires` expiry into the value, and `get_signed` and `get_private` return `None` once it has passed.

## Receiving webhooks

Callbacks from third parties such as payment providers or code hosts must first be proven to come from them. Define one type per source, whose `NAME` selects the configuration `webhooks.<name>` and whose `SCHEME` declares the sender's signature format, `Kxed` by default; take `VerifiedWebhook<Source>` as the handler argument:

<!-- not compiled: snippet -->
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

`SCHEME` takes a `WebhookScheme` from the table below, and `secret` holds the signing secret from the sender's dashboard as is, usually injected through the environment variable `KXED__WEBHOOKS__BILLING__SECRET`:

| Sender | `SCHEME` and configured `scheme` | Headers checked | `secret` |
| --- | --- | --- | --- |
| Stripe | `Stripe`, `stripe` | `Stripe-Signature` (`t=`, `v1=`) | the endpoint's `whsec_...` |
| GitHub | `Github`, `github` | `X-Hub-Signature-256` | the Secret in the webhook settings |
| Standard Webhooks (Svix, Clerk, Resend and others) | `StandardWebhooks`, `standard_webhooks` | `webhook-id`, `webhook-timestamp`, `webhook-signature`, also the `svix-` prefix | base64 starting with `whsec_` |
| Another service you write, or a kxed application | `Kxed` (default), `kxed` | `Kxed-Signature`, `Kxed-Timestamp` | a random string both sides agree on |

The configuration `webhooks.<name>.scheme` is optional; when written it must equal `SCHEME`, otherwise requests return 500 `webhook_scheme_mismatch`. Every format other than `kxed` requires `secret`; when it is missing or cannot be decoded, requests return 500 `webhook_secret_invalid`, and when the configuration also writes `scheme`, `config check` and startup fail already.

When the sender rotates its secret, write the new value into `secret` and move the old one into `webhooks.<name>.previous_secrets`, so callbacks signed by either verify during the transition. The signature covers the raw body, and `json()` decodes only after it verifies. A mismatched signature, a missing header, or a timestamp more than 5 minutes away from the local clock returns 403 `invalid_signature`. GitHub signatures carry no timestamp and have no time window.

Replays within those 5 minutes are not blocked. With the `cache` feature, deduplicate with `ctx.cache()?.once(&hook, async { .. }).await?`: the first time a delivery is seen it runs the `async` block and returns `Some`; a verbatim replay returns `None`. When the block returns `Err`, panics or the request is cancelled, the deduplication key is undone, so the sender's verbatim redelivery is processed again. Standard Webhooks and GitHub redeliveries carry the same key as the first delivery, and the GitHub format keeps it for 72 hours. The key is computed only from what the signature covers; `X-GitHub-Delivery` is outside the signature and cannot serve as a deduplication key.

Deduplication across several processes needs the cache's Redis backend. Keys written during a Redis primary failover can be lost, and `kxed` and Stripe redeliveries are re-signed with a new timestamp and so carry a new key, so the business still needs idempotency by event id, which `record_once` above stands for; the trade-offs are in [SECURITY.md](../../../SECURITY.md#入站-webhook).

When the `kxed` scheme has no `secret`, the key is derived from this application's own `app.key`, which only fits processes of the same application calling each other back. Between two different applications, configure the same explicit `secret`; do not share `app.key` for this: `app.key` also protects cookies, signed URLs and encrypted data, and sharing it means that once one application is compromised those boundaries fail for the other as well. In tests, `Webhook::new(WebhookScheme::Stripe, "whsec_test")?.sign(&body)` produces the headers the sender would send; a sender calls `ctx.webhook::<Billing>()?.sign(&body)` to get headers in this source's format and attaches them to the outgoing request. The details of each format are in [加密与签名 in SPEC](../../SPEC.md#加密与签名).

## Reference

- [`AUTH.md`](../../AUTH.md): browser cookie login, the boundary between JWT and stateful tokens, and the revocation contract
- [JSON two-step login in the auth README](../../../plugins/auth/README.md#json-两步登录): password plus TOTP or a recovery code for SPAs and mobile apps; the challenge is bound to the security stamp and the second step is limited per account, and accounts kept by Fly use `FlySecondFactors`
- [Audit fields](../../AUDIT.md): actor ids and `audit.actor_id_type`
- [fly-tenant example](../../../examples/fly-tenant/README.md): a multi-tenant back office with password plus TOTP login
