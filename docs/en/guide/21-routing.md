# Advanced routing

This page names routes and builds links from a name in a handler.

## Write the code

Create `Cargo.toml`:

```toml
[package]
name = "guide-routing"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

Create `src/posts.rs`:

```rust
use kxed::prelude::*;

pub(crate) async fn index(ctx: AppCtx) -> Result<String, AppErr> {
    let first = ctx.route_url("posts.show", &[("id", "first post")])?;
    Ok(format!("posts, first at {first}\n"))
}

pub(crate) async fn show(Path(id): Path<String>) -> String {
    format!("post {id}\n")
}
```

`src/main.rs`:

```rust
mod posts;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/posts", get(posts::index).name("posts.index"))
                .route("/posts/{id}", get(posts::show).name("posts.show"));
        })
        .run()
        .await
}
```

`.name(..)` is written on the `MethodRoute`, and `ctx.route_url(name, &[(parameter, value)])?` in a handler builds the path from the name; when the path changes, the code that builds links stays the same.

## Verification

```bash exec
curl --fail http://127.0.0.1:8080/posts
curl --fail http://127.0.0.1:8080/posts/first%20post
```

Expected output:

```text output
posts, first at /posts/first%20post
post first post
```

## Named routes

`ctx.route_url` returns a relative path with each parameter value percent-encoded as one path segment: a space becomes `%20` and `/` becomes `%2F`; a `{*rest}` wildcard keeps the `/` in its value. For an absolute address prepend `app.url`, and for a signed link hand the path to `ctx.signer()?.sign_url(..)`, see [Signed URLs](18-signing-webhooks.md).

A name is unique across the application's route table, and a group's prefix is not part of the name. Two routes with the same name are a startup error, and `config check` lists it too. An unknown name, a missing parameter, an empty parameter or a parameter that is not in the path returns 500 `http_route_not_found`; all of these are wiring errors. The name column of `./app routes` shows the route name.

Task, Cron and Resident contexts have no `route_url` method; take the `AppCtx` with `ctx.app()` first and call it there, for example to build a link in a notification email.

## Reference

- [SPEC section 1.1](../../SPEC.md#11-能力边界): the named route contract
- [HTTP routes](02-http.md): `Router`, `MethodRoute` and route groups
