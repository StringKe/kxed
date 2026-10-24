# Advanced responses

This page gives a JSON response an ETag so unchanged data comes back as a 304, then moves follow-up work such as sending a receipt to after the response is sent.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-responses"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`src/main.rs`:

```rust
use kxed::http::Etagged;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Serialize)]
struct Price {
    sku: String,
    cents: u64,
}

#[derive(Default)]
struct Receipts(AtomicU64);

async fn price(Path(sku): Path<String>) -> Etagged<Price> {
    Etagged(Price { sku, cents: 1999 })
}

async fn order(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.after_response(|ctx| async move {
        ctx.require_state::<Receipts>()?.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })?;
    Ok("accepted\n")
}

async fn receipts(ctx: AppCtx) -> Result<String, AppErr> {
    let sent = ctx.require_state::<Receipts>()?.0.load(Ordering::Relaxed);
    Ok(format!("receipts sent: {sent}\n"))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(Receipts::default())
        .routes(|router| {
            router.get("/prices/{sku}", price);
            router.post("/orders", order);
            router.get("/receipts", receipts);
        })
        .run()
        .await
}
```

`Etagged(value)` serializes the value to JSON like `Json(value)` does, and also writes a weak ETag computed from the serialized body into the response headers. The closure registered with `ctx.after_response(..)` runs only after `accepted` has been sent, and the client does not wait for it.

## Verification

```bash exec
url=http://127.0.0.1:8080/prices/tea
tag=$(curl --silent --include "$url" | tr -d '\r' | sed -n 's/^[Ee][Tt]ag: //p')
echo "$tag" | cut -c1-3
curl --silent --output /dev/null --write-out '%{http_code}\n' "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --head --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header 'If-None-Match: W/"stale"' "$url"
curl --fail --silent -X POST http://127.0.0.1:8080/orders
curl --fail --silent http://127.0.0.1:8080/receipts
```

Expected output:

```text output
W/"
200
304
304
200
accepted
receipts sent: 1
```

## ETag and 304

The ETag is the blake3 digest of the serialized body with a `W/` prefix, meaning a semantically equal copy may be reused, and the compressed and uncompressed responses share one value. The same data gives the same ETag, and every process computes the same one, so a hit survives a load balancer switching processes.

When the `If-None-Match` of a GET or HEAD request lists this value (compared item by item, ignoring the `W/` prefix, with `*` matching any value), the framework turns the response into a 304: no body, the `ETag`, `Vary`, `Cache-Control`, `Set-Cookie` and similar headers kept, `Content-Type` and `Content-Length` removed. A miss is the usual 200. Other methods skip this check, so a POST carrying `If-None-Match` runs as usual and returns 200.

The handler still runs and serializes every time; a 304 saves the transfer and the client-side parsing, not the query. When the data has a version column or a modification time, compare the `If-None-Match` request header yourself and return `StatusCode::NOT_MODIFIED` directly to skip the query as well; the framework does not compare an `ETag` header the handler writes itself.

## Work after the response

`ctx.after_response(|ctx| async move { .. })?` is Laravel's `defer`: after the response body has been written (or the client has disconnected), this process calls the closures the request registered, in registration order. When a closure returns `Err` the framework writes a warn log with the status and code but not the message; a panic counts as a handler panic.

The closure receives a new `ctx` with the same request id, signed-in identity and client IP as the request. The request has ended once the response is written and the handler's `ctx` is cancelled with it, so database queries and outbound calls inside the closure use this new `ctx`: it is not cancelled with the request, and its deadline is the moment this work starts plus `server.http.handler_timeout`. Other per-request state does not carry over: with `database.read_connection` configured, `ctx.read_db()` returns to the primary for the rest of a request once the handler has called `ctx.db()`, but `ctx.read_db()` inside the closure is still the read replica and may miss rows this request just wrote; use `ctx.db()` there.

When the response is a 5xx, or the handler timed out or panicked, the registered futures are dropped without running; a 4xx runs them as usual. A request may register at most 16; the 17th returns 500 `http_after_response_exceeded`. Only an HTTP handler can register: contexts in Tasks, Cron, Event subscribers and WebSocket connections, and calls made after the response was produced, return 500 `http_after_response_unsupported`.

At shutdown the HTTP drain waits for these futures, and cancels them together with the connections when the graceful window ends; the shutdown error counts them apart from the connections: `cancelled 1 after_response task(s)`. A crash or a forced kill loses them, and they are never retried. Work that must not be lost, needs retries or should run in another process is a Task: `ctx.submit(task).await?`, see [Background tasks](04-tasks.md).

## Reference

- [SPEC section 1.1](../../SPEC.md#11-能力边界): the dynamic response ETag and work-after-response contracts
- [HTTP routes](02-http.md): handler return values, `Json` and the context methods
