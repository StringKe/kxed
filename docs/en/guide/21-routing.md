# Advanced routing

This page names routes, builds links from a name, and registers a set of CRUD routes in one line.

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

pub(crate) async fn home(ctx: AppCtx) -> Result<String, AppErr> {
    Ok(format!("see {}\n", ctx.route_url("posts.index", &[])?))
}

pub(crate) async fn index(ctx: AppCtx) -> Result<String, AppErr> {
    let first = ctx.route_url("posts.show", &[("id", "first post")])?;
    Ok(format!("posts, first at {first}\n"))
}

pub(crate) async fn store() -> (StatusCode, &'static str) {
    (StatusCode::CREATED, "created\n")
}

pub(crate) async fn show(Path(id): Path<String>) -> String {
    format!("post {id}\n")
}

pub(crate) async fn update(Path(id): Path<String>) -> String {
    format!("updated {id}\n")
}
```

`src/main.rs`:

```rust
mod posts;

use kxed::http::ResourceRoutes;
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(posts::home).name("home")).resource(
                "posts",
                ResourceRoutes::new()
                    .index(posts::index)
                    .store(posts::store)
                    .show(posts::show)
                    .update(posts::update),
            );
        })
        .run()
        .await
}
```

`.name(..)` is written on the `MethodRoute`, and `ctx.route_url(name, &[(parameter, value)])?` in a handler builds the path from the name; when the path changes, the code that builds links stays the same. `resource("posts", ..)` registers the routes under `/posts` by convention, and the route names are `<resource>.<action>` such as `posts.index`.

## Verification

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/posts
curl --fail http://127.0.0.1:8080/posts/first%20post
curl --fail -X PATCH http://127.0.0.1:8080/posts/7
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/posts
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE http://127.0.0.1:8080/posts/7
```

Expected output:

```text output
see /posts
posts, first at /posts/first%20post
post first post
updated 7
201
405
```

## Named routes

`ctx.route_url` returns a relative path with each parameter value percent-encoded as one path segment: a space becomes `%20` and `/` becomes `%2F`; a `{*rest}` wildcard keeps the `/` in its value. For an absolute address prepend `app.url`, and for a signed link hand the path to `ctx.signer()?.sign_url(..)`, see [Signed URLs](18-signing-webhooks.md).

A name is unique across the application's route table, and a group's prefix is not part of the name. Two routes with the same name are a startup error, and `config check` lists it too. An unknown name, a missing parameter, an empty parameter or a parameter that is not in the path returns 500 `http_route_not_found`; all of these are wiring errors. The name column of `./app routes` shows the route name.

Task, Cron and Resident contexts have no `route_url` method; take the `AppCtx` with `ctx.app()` first and call it there, for example to build a link in a notification email.

## Resource routes

`router.resource(name, ResourceRoutes::new()..)` matches Laravel's `Route::resource` and Rails' `resources`, and registers only the actions given on `ResourceRoutes`:

| Action | Method and path | Route name |
|---|---|---|
| `index` | GET `/posts` | `posts.index` |
| `create` | GET `/posts/create` | `posts.create` |
| `store` | POST `/posts` | `posts.store` |
| `show` | GET `/posts/{id}` | `posts.show` |
| `edit` | GET `/posts/{id}/edit` | `posts.edit` |
| `update` | PUT and PATCH `/posts/{id}` | `posts.update` |
| `destroy` | DELETE `/posts/{id}` | `posts.destroy` |

The path parameter is named `id`, and a handler takes it with `Path<T>`. An action that is not given is not registered: a method missing on an existing path answers 405, and a missing path answers 404. `create` and `edit` are server-rendered form pages, so a JSON API usually gives only the other five.

The resource name is one path segment of letters, digits, `_` and `-`; anything else is a startup error. Inside a `group` the paths follow the group prefix and the route names do not carry it, so the same resource name in two groups fails startup on the duplicate route names. Nested resources and shallow routes are not provided; write the routes under a parent resource one by one with `route`. `./app routes` lists each of these routes with its name.

## Reference

- [SPEC section 1.1](../../SPEC.md#11-能力边界): the named route and resource route contracts
- [HTTP routes](02-http.md): `Router`, `MethodRoute` and route groups
