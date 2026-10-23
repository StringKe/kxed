# 路由进阶

本篇给路由起名、按名字生成链接，用一行登记一组 CRUD 路由，并给要下线的 API 版本加弃用响应头。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-routing"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/posts.rs`：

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

`src/main.rs`：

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

`.name(..)` 写在 `MethodRoute` 上，handler 里 `ctx.route_url(name, &[(参数名, 值)])?` 按名字生成路径；路径改了，生成链接的代码不用跟着改。`resource("posts", ..)` 按约定登记 `/posts` 下的路由，路由名是 `posts.index` 这样的 `<资源名>.<动作>`。`/v1` 组是要下线的旧版本，组内响应带弃用与下线时刻。

## 验证

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/posts
curl --fail http://127.0.0.1:8080/posts/first%20post
curl --fail -X PATCH http://127.0.0.1:8080/posts/7
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/posts
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE http://127.0.0.1:8080/posts/7
curl --silent --include http://127.0.0.1:8080/v1/posts | tr -d '\r' | grep -i -E '^(deprecation|sunset):'
```

预期输出：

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

## 命名路由

`ctx.route_url` 返回相对路径，每个参数值按一个路径段 percent-encode，例如空格写成 `%20`、`?` 写成 `%3F`。要绝对地址时在前面拼 `app.url`，要签名的链接把路径交给 `ctx.signer()?.sign_url(..)`，见 [签名 URL](18-signing-webhooks.md)。

普通参数的值不能含 `/`，也不能是 `.` 或 `..`：这类值编码成 `%2F`、`%2E` 后，`AuthPlugin` 与 `AuthorizationPlugin` 按解码后的路径裁决时看到的段数变了，请求回 400，所以 `route_url` 不生成这种地址，业务 ID 不要取 `.` 与 `..`。值里要带 `/` 时把路径参数写成 `{*rest}` 通配段，它保留值里的 `/`，但拒绝空段与 dot 段，以免生成 `//evil.com` 这类站外地址。

名字在整张应用路由表里唯一，组的前缀不进名字。两条路由同名是启动错误，`config check` 同样列出。名字不存在、缺参数、参数为空、普通参数含 `/` 或为 `.`、`..`、通配值有空段或 dot 段、给了路径里没有的参数时返回 500 `http_route_not_found`。`./app routes` 的 name 列显示路由名。

Task、Cron 与 Resident 的上下文没有 `route_url` 方法，先用 `ctx.app()` 取到 `AppCtx` 再调用，例如在通知邮件里拼链接。

## 资源路由

`router.resource(name, ResourceRoutes::new()..)` 对应 Laravel 的 `Route::resource` 与 Rails 的 `resources`，只登记 `ResourceRoutes` 上给出的动作：

| 动作 | 方法与路径 | 路由名 |
|---|---|---|
| `index` | GET `/posts` | `posts.index` |
| `create` | GET `/posts/create` | `posts.create` |
| `store` | POST `/posts` | `posts.store` |
| `show` | GET `/posts/{id}` | `posts.show` |
| `edit` | GET `/posts/{id}/edit` | `posts.edit` |
| `update` | PUT 与 PATCH `/posts/{id}` | `posts.update` |
| `destroy` | DELETE `/posts/{id}` | `posts.destroy` |

路径参数名是 `id`，handler 用 `Path<T>` 取。没给的动作不登记：路径存在而方法没登记时回 405，路径不存在时回 404。`create` 与 `edit` 是服务端渲染的表单页，JSON API 通常只给其余五个。

资源名是一个路径段，只含字母、数字、`_` 与 `-`，否则是启动错误。在 `group` 里路径接在组前缀之后，路由名不带前缀，两个组里登记同名资源会因路由名重复而启动失败。不做嵌套资源与 shallow 路由，父资源下的路由用 `route` 逐条写。`./app routes` 逐条列出这些路由与路由名。

## API 弃用响应头

要下线的 API 版本放进一个组：`deprecated(since)` 让组内响应带 RFC 9745 的 `Deprecation: @<unix 秒>`，`sunset(at)` 带 RFC 8594 的 `Sunset: <HTTP-date>`，客户端与网关据此提示迁移。两者只作用于这一组与其中嵌套的组，内层组的时刻优先，handler 自己写的同名头不覆盖，组内中间件拒绝的响应与方法不符的 405 同样带上；未匹配任何路由的 404 不属于这一组，不带这两个头。

`sunset` 早于 `deprecated`、时刻在 1970 年之前，或组里有 WebSocket 路由、没有路由，都是启动错误，`config check` 同样列出。

## 同一 session 的请求串行

同一个浏览器并发提交时，每个请求各自读 session、各自保存，后保存的会覆盖先保存的。开了 `session` 的应用在这类路由上挂 `session_block(lease_duration, wait)`（对应 Laravel 的 `Route::block`），例如 `post(add_to_cart).layer(session_block(Duration::from_secs(10), Duration::from_secs(5)))`：同一 session 的请求排队执行，后一个读到前一个保存的值；等 `wait` 仍轮不到时返回 429 `session_busy`。

`lease_duration` 是一个请求最长占用的时长，到期自动放开，要大于这条路由最长的处理时间。memory、redis、database 三个后端都支持，自定义 session 后端没实现租约时启动失败，细节见 [Session README 的会话锁](../../plugins/session/README.md#会话锁)。

## 参考

- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：命名路由、资源路由与 API 弃用响应头的合同
- [HTTP 路由](02-http.md)：`Router`、`MethodRoute` 与路由分组
- [Session README 的会话锁](../../plugins/session/README.md#会话锁)：`session_block` 的租约、错误与后端合同
