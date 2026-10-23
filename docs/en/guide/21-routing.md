# Advanced routing

This page names routes, builds links from a name, registers a set of CRUD routes in one line, and adds deprecation headers to an API version that is going away.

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
use std::time::{Duration, SystemTime};

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/", get(posts::home).name("home"))
                .resource(
                    "posts",
                    ResourceRoutes::new()
                        .index(posts::index)
                        .store(posts::store)
                        .show(posts::show)
                        .update(posts::update),
                )
                .group("/v1", |v1| {
                    v1.deprecated(SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600))
                        .sunset(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_761_600))
                        .route("/posts", get(posts::index));
                });
        })
        .run()
        .await
}
```

`.name(..)` is written on the `MethodRoute`, and `ctx.route_url(name, &[(parameter, value)])?` in a handler builds the path from the name; when the path changes, the code that builds links stays the same. `resource("posts", ..)` registers the routes under `/posts` by convention, and the route names are `<resource>.<action>` such as `posts.index`. The `/v1` group is an old version that is going away, and its responses carry the deprecation and sunset times.

## Verification

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/posts
curl --fail http://127.0.0.1:8080/posts/first%20post
curl --fail -X PATCH http://127.0.0.1:8080/posts/7
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/posts
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE http://127.0.0.1:8080/posts/7
curl --silent --include http://127.0.0.1:8080/v1/posts | tr -d '\r' | grep -i -E '^(deprecation|sunset):'
```

Expected output:

```text output
see /posts
posts, first at /posts/first%20post
post first post
updated 7
201
405
deprecation: @1767225600
sunset: Fri, 01 Jan 2027 00:00:00 GMT
```

## Named routes

`ctx.route_url` returns a relative path with each parameter value percent-encoded as one path segment, for example a space becomes `%20` and `?` becomes `%3F`. For an absolute address prepend `app.url`, and for a signed link hand the path to `ctx.signer()?.sign_url(..)`, see [Signed URLs](18-signing-webhooks.md).

A plain parameter value cannot contain `/` and cannot be `.` or `..`: once encoded as `%2F` or `%2E`, `AuthPlugin` and `AuthorizationPlugin` judge the decoded path, see a different number of segments, and answer 400, so `route_url` does not build such an address, and business IDs should avoid `.` and `..`. When a value has to carry `/`, write the path parameter as a `{*rest}` wildcard, which keeps the `/` in its value but refuses empty and dot segments, so it never builds an off-site address such as `//evil.com`.

A name is unique across the application's route table, and a group's prefix is not part of the name. Two routes with the same name are a startup error, and `config check` lists it too. An unknown name, a missing parameter, an empty parameter, a plain parameter that contains `/` or is `.` or `..`, a wildcard value with an empty or dot segment, or a parameter that is not in the path returns 500 `http_route_not_found`. The name column of `./app routes` shows the route name.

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

## API deprecation headers

Put an API version that is going away into a group: `deprecated(since)` makes its responses carry RFC 9745 `Deprecation: @<unix seconds>`, and `sunset(at)` carries RFC 8594 `Sunset: <HTTP-date>`, so clients and gateways can prompt a migration. Both apply only to that group and the groups nested in it; an inner group's times win, a header the handler wrote itself is kept, and responses refused by the group's middleware and a 405 for a wrong method carry them too; a 404 for a path that matches no route does not belong to the group and carries neither header.

A `sunset` earlier than `deprecated`, a time before 1970, or a group with WebSocket routes or no routes is a startup error, and `config check` lists it too.

## Serializing requests of one session

When one browser submits concurrently, each request reads the session and saves it on its own, and the later save overwrites the earlier one. With `session` enabled, put `session_block(lease_duration, wait)` (Laravel's `Route::block`) on such routes, for example `post(add_to_cart).layer(session_block(Duration::from_secs(10), Duration::from_secs(5)))`: requests of the same session run one after another, and the later one reads what the earlier one saved; a request that still has no turn after `wait` gets 429 `session_busy`.

`lease_duration` is the longest time one request holds the session; the lease expires on its own after it, so make it longer than the slowest handling of the route. The memory, redis and database backends all support it, and a custom session backend without leases fails startup; see [the session lock in the Session README](../../../plugins/session/README.md#会话锁).

## Reference

- [SPEC section 1.1](../../SPEC.md#11-能力边界): the named route, resource route and API deprecation header contracts
- [HTTP routes](02-http.md): `Router`, `MethodRoute` and route groups
- [The session lock in the Session README](../../../plugins/session/README.md#会话锁): the leases, errors and backend contract of `session_block`
