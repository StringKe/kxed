# Signed URLs, encryption and webhooks

This page issues an unsubscribe link with an expiry, serves a route that only accepts signed requests, and receives a webhook callback verified by its HMAC-SHA256 signature.

## Write the code

Create `Cargo.toml`; signing, encryption and webhook verification are part of the framework, so no feature is needed:

```toml
[package]
name = "guide-signing-webhooks"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

The caller is another service you write; both sides agree on a random string as the signing secret and use the default `kxed` format. A real deployment puts the secret in the environment variable `KXED__WEBHOOKS__BILLING__SECRET` instead of a file.

Create `config/webhooks.toml`:

```toml
[billing]
secret = "local-test-secret"
```

Create `src/main.rs`:

```rust
use kxed::prelude::*;
use std::time::Duration;

/// `NAME` selects the configuration `webhooks.billing`.
struct Billing;

impl WebhookSource for Billing {
    const NAME: &'static str = "billing";
}

#[derive(Deserialize)]
struct BillingEvent {
    id: String,
}

/// The link is valid for 24 hours; changing the path, the query or `expires` breaks the signature.
async fn invite(ctx: AppCtx) -> Result<String, AppErr> {
    let link = ctx
        .signer()?
        .sign_url("/unsubscribe?u=7", Some(Duration::from_secs(86_400)))?;
    Ok(format!("{link}\n"))
}

async fn unsubscribe() -> &'static str {
    "unsubscribed\n"
}

/// The signature is checked over the raw body; `json()` decodes only after it verifies.
async fn billing_hook(hook: VerifiedWebhook<Billing>) -> Result<String, AppErr> {
    let event: BillingEvent = hook.json()?;
    Ok(format!("received {}\n", event.id))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .webhook::<Billing>()
        .routes(|router| {
            router
                .route("/invite", get(invite))
                .route("/unsubscribe", get(unsubscribe).layer(require_signature()))
                .route("/hooks/billing", post(billing_hook));
        })
        .run()
        .await
}
```

`.webhook::<Billing>()` registers the source with the config check. `Billing` here uses the default `kxed` scheme, whose key is derived from `app.key` when no `secret` is written, so `config check` and startup fail only when both are missing; a third-party scheme fails them when `secret` is missing or cannot be decoded, instead of waiting for the first callback. The check also warns about source names under `webhooks` that no registered source uses, which are usually typos. Signed URLs and encryption use the application key `app.key`; the first verification command generates it.

## Verification

Generate a 64-byte `app.key` and write it into the `app` configuration:

```bash exec
printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > config/app.toml
```

Start the process:

```bash run
cargo run
```

Fetch a signed link and open it, then change `u=7` to `u=8`, and finally request the address without a signature:

```bash exec
LINK=$(curl --fail --silent http://127.0.0.1:8080/invite)
curl --fail --silent "http://127.0.0.1:8080$LINK"
curl --silent --output /dev/null --write-out '%{http_code}\n' "http://127.0.0.1:8080$(printf '%s' "$LINK" | sed 's/u=7/u=8/')"
curl --silent --output /dev/null --write-out '%{http_code}\n' 'http://127.0.0.1:8080/unsubscribe?u=7'
```

Expected output:

```text output
unsubscribed
403
403
```

Sign a callback in the `kxed` format: the MAC input is the timestamp, `.` and the body, and the key is the agreed random string. Send a correctly signed callback, then reuse the same signature with another body:

```bash exec
TS=$(date +%s)
BODY='{"id":"evt_1"}'
SIG=$(printf '%s.%s' "$TS" "$BODY" | openssl dgst -sha256 -hmac 'local-test-secret' | sed 's/^.*= //')
curl --fail --silent -H "kxed-timestamp: $TS" -H "kxed-signature: sha256=$SIG" -d "$BODY" http://127.0.0.1:8080/hooks/billing
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "kxed-timestamp: $TS" -H "kxed-signature: sha256=$SIG" -d '{"id":"evt_2"}' http://127.0.0.1:8080/hooks/billing
```

Expected output:

```text output
received evt_1
403
```

## Encryption and signing

Data the client keeps, such as unsubscribe links, invitation tokens and cart cookies, has to resist tampering or stay unreadable to the client. In production, generate `app.key` with `openssl rand 64 | base64 | tr -d '\n'`, put it in `KXED__APP__KEY`, and give every process in the cluster the same value.

The prelude imports `AppCtxCrypto` anonymously, so any context encrypts and decrypts through `ctx.crypto()?` and signs URLs and tokens through `ctx.signer()?`; `Cookies` is a handler argument, and what it writes becomes `Set-Cookie` on the response:

<!-- not compiled: snippet -->
```rust,ignore
use std::time::Duration;

async fn invite(ctx: AppCtx) -> Result<String, AppErr> {
    let link = ctx.signer()?.sign_url("/unsubscribe?u=7", Some(Duration::from_secs(86_400)))?;
    let token = ctx.signer()?.sign_token("invite", &7u64, Duration::from_secs(3_600))?;
    let secret = ctx.crypto()?.encrypt_json("billing card", &serde_json::json!({"card": "4242"}))?;
    Ok(format!("{link} {token} {secret}"))
}

async fn cart(cookies: Cookies) -> Result<&'static str, AppErr> {
    cookies.add_private(Cookie::new("cart", "sku-7"))?;
    Ok("ok")
}

router.route("/unsubscribe", get(|| async { "unsubscribed" }).layer(require_signature()));
```

An invalid, altered or expired signature returns 403 `signature_invalid`; `require_signature()` sits on the route, so the handler only sees signed requests. `sign_token` signs without encrypting and the holder can read the payload; content that must stay secret goes through `encrypt_json`. `sign_url` returns a site-relative address by default and an absolute one once `app.url` is set. To rotate, write the new key into `app.key` and move the old one into `app.previous_keys`; what the old key signed still verifies during the transition. The format and rotation steps are in the [crypto README](../../../crates/core/src/crypto/README.md).

Like `sign_token`, `encrypt_json` takes a purpose as its first argument, and decrypting names the same purpose; the ciphertext of one field does not open under another purpose. Changing a purpose string changes how the ciphertext is read, so stored ciphertext must be exported as plaintext and written back under the new purpose; the steps are in the [upgrading guide](../../UPGRADING.md#crypto-purpose).

The `Cookies::add` family sets `Secure` by default and omits it when `app.url` is an `http://` address; `add_signed` and `add_private` put the `Max-Age` or `Expires` expiry into the value, and `get_signed` and `get_private` return `None` once it has passed.

## Receiving webhooks

Callbacks from third parties such as payment providers or code hosts must first be proven to come from them. `Billing` on this page is one such source: its `NAME` selects the configuration `webhooks.<name>`, and the handler argument is `VerifiedWebhook<Source>`. `SCHEME` in `impl WebhookSource` declares the sender's signature format, `Kxed` by default, and `secret` holds the signing secret from the sender's dashboard as is:

| Sender | `SCHEME` | Headers checked | `secret` |
| --- | --- | --- | --- |
| Stripe | `Stripe` | `Stripe-Signature` (`t=`, `v1=`) | the endpoint's `whsec_...` |
| GitHub | `Github` | `X-Hub-Signature-256` | the Secret in the webhook settings |
| Standard Webhooks (Svix, Clerk, Resend and others) | `StandardWebhooks` | `webhook-id`, `webhook-timestamp`, `webhook-signature`, also the `svix-` prefix | base64 starting with `whsec_` |
| Another service you write, or a kxed application | `Kxed` (default) | `Kxed-Signature`, `Kxed-Timestamp` | a random string both sides agree on |

When the sender is Stripe, add `const SCHEME: WebhookScheme = WebhookScheme::Stripe;` to `impl WebhookSource for Billing`; `WebhookScheme` is in the prelude too. The format is declared only here, and the configuration only holds secrets. Every format other than `kxed` requires `secret`: with `.webhook::<Billing>()` registered, a missing or undecodable secret fails `config check` and startup; without the registration, requests return 500 `webhook_invalid_secret` only when they arrive, and the first use of the source logs a warn asking for `.webhook::<Billing>()`.

When the sender rotates its secret, write the new value into `secret` and move the old one into `webhooks.<name>.previous_secrets`, so callbacks signed by either verify during the transition. The signature covers the raw body, and `json()` decodes only after it verifies. A mismatched signature, a missing header, or a timestamp more than 5 minutes away from the local clock returns 403 `signature_invalid`. GitHub signatures carry no timestamp and have no time window.

Replays within those 5 minutes are not blocked. With the `cache` feature, deduplicate with `ctx.cache()?.once(&hook, async { .. }).await?`: the first time a delivery is seen it runs the `async` block and returns `Some`; a verbatim replay, and the same delivery arriving while it is still processed, return `None`. When the block returns `Err`, panics or the request is cancelled, the deduplication key is undone, so the sender's verbatim redelivery is processed again. When the process crashes mid-processing the undo cannot run; the processing marker stays for at most `WEBHOOK_PROCESSING_TTL` (60 seconds), redeliveries within that time count as replays, and later ones are processed.

After a successful run, Standard Webhooks and GitHub redeliveries carry the same key as the first delivery, and the GitHub format keeps it for 72 hours. The key is computed only from what the signature covers; `X-GitHub-Delivery` is outside the signature and cannot serve as a deduplication key.

The deduplication records live in the cache: the default in-process cache only stops replays that land on the same process, and with N>1 only the Redis backend (`cache.backend = "redis"`) deduplicates across the cluster. Keys written during a Redis primary failover can be lost, and `kxed` and Stripe redeliveries are re-signed with a new timestamp and so carry a new key, so the business still needs idempotency by event id, for example a unique constraint on the event id; the trade-offs are in [SECURITY.md](../../../SECURITY.md#入站-webhook).

When the `kxed` scheme has no `secret`, the key is derived from this application's own `app.key`, which only fits processes of the same application calling each other back. Between two different applications, configure the same explicit `secret`; do not share `app.key` for this: `app.key` also protects cookies, signed URLs and encrypted data, and sharing it means that once one application is compromised those boundaries fail for the other as well. In tests, `Webhook::new(WebhookScheme::Stripe, "whsec_test")?.sign(&body)` produces the headers the sender would send; a sender calls `ctx.webhook::<Billing>()?.sign(&body)` to get headers in this source's format and attaches them to the outgoing request. The details of each format are in [加密与签名 in SPEC](../../SPEC.md#加密与签名).

## Reference

- [crypto README](../../../crates/core/src/crypto/README.md): key derivation, the format of each use and the rotation steps
- [加密与签名 in SPEC](../../SPEC.md#加密与签名): the headers, MAC inputs and deduplication keys of each webhook format
- [Authentication](13-auth.md): login, protected routes and authorization
