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

## Reference

- [openapi README](../../../plugins/openapi/README.md): config keys, the schemas of framework types and merging security schemes with `with_document`
- [SPEC scope](../../SPEC.md#11-能力边界): the fields and cursor format of JSON list pagination
- [HTTP routes](02-http.md): handlers, route groups and `AppErr`
