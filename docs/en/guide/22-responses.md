# Advanced responses

This page gives a JSON response an ETag, so a client that comes back with the last ETag gets a 304 without the body when the data has not changed.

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

#[derive(Serialize)]
struct Price {
    sku: String,
    cents: u64,
}

async fn price(Path(sku): Path<String>) -> Etagged<Price> {
    Etagged(Price { sku, cents: 1999 })
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.get("/prices/{sku}", price);
        })
        .run()
        .await
}
```

`Etagged(value)` serializes the value to JSON like `Json(value)` does, and also writes a weak ETag computed from the serialized body into the response headers.

## Verification

```bash exec
url=http://127.0.0.1:8080/prices/tea
tag=$(curl --silent --include "$url" | tr -d '\r' | sed -n 's/^[Ee][Tt]ag: //p')
echo "$tag" | cut -c1-3
curl --silent --output /dev/null --write-out '%{http_code}\n' "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --head --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header 'If-None-Match: W/"stale"' "$url"
```

Expected output:

```text output
W/"
200
304
304
200
```

## ETag and 304

The ETag is the blake3 digest of the serialized body with a `W/` prefix, meaning a semantically equal copy may be reused, and the compressed and uncompressed responses share one value. The same data gives the same ETag, and every process computes the same one, so a hit survives a load balancer switching processes.

When the `If-None-Match` of a GET or HEAD request lists this value (compared item by item, ignoring the `W/` prefix, with `*` matching any value), the framework turns the response into a 304: no body, the `ETag`, `Vary`, `Cache-Control`, `Set-Cookie` and similar headers kept, `Content-Type` and `Content-Length` removed. A miss is the usual 200. Other methods skip this check, so a POST carrying `If-None-Match` runs as usual and returns 200.

The handler still runs and serializes every time; a 304 saves the transfer and the client-side parsing, not the query. When the data has a version column or a modification time, compare the `If-None-Match` request header yourself and return `StatusCode::NOT_MODIFIED` directly to skip the query as well; the framework does not compare an `ETag` header the handler writes itself.

## Reference

- [SPEC section 1.1](../../SPEC.md#11-能力边界): the dynamic response ETag contract
- [HTTP routes](02-http.md): handler return values and `Json`
