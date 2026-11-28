# 路由进阶

本篇实现按路由名反查链接、一行注册 REST 资源路由，以及为待下线的接口组附加弃用响应头。当应用路径变多或需要平滑迁移 `/v1` 接口时使用这些路由组织能力。

## 编写路由示例

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)。

第 1 步，新建 `Cargo.toml`：

```toml
[package]
name = "guide-routing"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.2-alpha"
```

第 2 步，新建 `src/posts.rs`，在 `home` 与 `index` 中通过 `ctx.route_url` 按名字生成跳转路径：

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

第 3 步，挂载命名首页、`posts` 资源路由与 `/v1` 弃用路由组，写 `src/main.rs`：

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

这段路由表用到了三项能力：

- `.name("home")` 为单条方法路由命名，业务代码改用名字反查路径后，调整 URL 前缀无需逐处改字符串。
- `.resource("posts", ..)` 一次挂载一组标准 REST 路径，并自动生成 `posts.index`、`posts.show` 等路由名。
- `.deprecated(..)` 与 `.sunset(..)` 为 `/v1` 分组下的所有响应自动写入标准弃用与下线时间头。

## 验证

在工程目录启动 `cargo run`，另开终端执行以下命令（[阅读约定](README.md#怎么读)）：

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

- `/` 与 `/posts` 返回的路径由 `route_url` 生成，参数 `"first post"` 中的空格自动编码为 `%20`。
- `POST /posts` 命中已注册的 `store` 返回 `201`；`DELETE /posts/7` 因未注册 `destroy` 动作返回 `405`。
- `GET /v1/posts` 自动附带 `deprecation` 与 `sunset` 响应头，组外的 `/posts` 不受影响。

## 命名路由

`ctx.route_url(name, &[("key", "value")])?` 按路由名填入参数并返回相对路径：

- **拼完整地址与防篡改链接**：生成完整域名地址时在前面拼接 `app.url`；生成带有效期的签名链接时将结果传给 `ctx.signer()?.sign_url(..)`（见 [签名 URL](18-signing-webhooks.md)）。在 Task、Cron 或 Resident 里先调 `ctx.app()` 取得 `AppCtx` 再生成链接。
- **参数安全编码**：每个参数按单段路径做 percent-encode。普通参数 `{id}` 的值禁止包含 `/`、`.` 或 `..`，防止解码后改变路径层级绕过权限规则；确实需要传入多段路径时改用 `{*rest}` 通配段（同样拒绝空段、`.`、`..`，避免拼出 `//evil.com`）。
- **全局唯一与排错**：路由名在全应用内唯一，外层 `group` 的路径前缀不会拼进路由名，重名会在启动时报错。运行 `./app routes` 可在 `name` 列查看全部已注册路由名；查无此名、缺参或参数违规统一返回 500 `http_route_not_found`。

## 资源路由

`router.resource("posts", ResourceRoutes::new()..)` 按约定把传入的 handler 展开为标准路径与路由名：

| 动作方法 | HTTP 方法与路径 | 自动注册的路由名 |
| --- | --- | --- |
| `index` | GET `/posts` | `posts.index` |
| `create` | GET `/posts/create` | `posts.create` |
| `store` | POST `/posts` | `posts.store` |
| `show` | GET `/posts/{id}` | `posts.show` |
| `edit` | GET `/posts/{id}/edit` | `posts.edit` |
| `update` | PUT 与 PATCH `/posts/{id}` | `posts.update` |
| `destroy` | DELETE `/posts/{id}` | `posts.destroy` |

- **只挂载传入的动作**：JSON 接口通常只传除 `create`、`edit` 外的五个动作；同路径下未挂载的 HTTP 方法自动返回 405，路径完全不存在返回 404。
- **命名约束与分组**：资源名仅限字母、数字、`_` 与 `-`，单记录路径参数固定为 `id`（用 `Path<T>` 提取）。放进 `group` 时路径自动加上组前缀，但路由名仍为 `posts.*`，因此不能在两个分组里注册同名资源。
- **不设嵌套资源语法**：父子层级路径（如 `/posts/{post_id}/comments`）直接用 `.route(..)` 逐条声明，可读性更直观。

## API 弃用响应头

在待淘汰版本的 `group` 上链式调用 `deprecated(since)` 与 `sunset(at)` 即可向调用方预告下线计划：

- **标准头格式**：`deprecated` 输出 RFC 9745 的 `Deprecation: @<unix 秒>`，`sunset` 输出 RFC 8594 的 `Sunset: <HTTP-date>`。
- **覆盖范围**：对组内及嵌套子组的正常响应、中间件拦截响应与 405 响应均生效（内层子组时间优先，且不覆盖 handler 手写的同名头）；未命中任何路由的 404 响应不带这两个头。
- **启动预检**：若 `sunset` 早于 `deprecated`、时间早于 1970 年、组内包含 WebSocket 路由或组内没有任何路由，`./app config check` 与启动会直接报错拦住。

## 同一会话并发串行

同一浏览器并发发起多个读写 Session 的请求（如快速连点「加入购物车」）时，后结束的请求可能覆盖先写入的数据。开启 `session` 特性后，可在需要串行化的路由上挂载 `session_block(lease_duration, wait)`：

- **按会话排队**：例如 `post(add_to_cart).layer(session_block(Duration::from_secs(10), Duration::from_secs(5)))` 会让同一 Session 的请求依次执行，等待超过 `5` 秒仍未拿到锁时返回 429 `session_busy`。
- **租约与后端**：`lease_duration` 应大于该接口的最长处理耗时，锁到期自动释放；内置的 memory、redis、database 会话后端均已支持，详见 [Session 会话锁](../../crates/plugins/docs/SESSION.md#会话锁)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示路由名重复 | 在 `/v1` 和 `/v2` 两个分组里分别调了 `.resource("posts", ..)`，生成的 `posts.*` 名字撞车 | `/v1` 分组改用 `.route(..)` 手动指定不同路由名（如 `"v1.posts.index"`） |
| 调 `ctx.route_url` 返回 `500` `http_route_not_found` | 路由名拼错、少传了路径占位符参数，或单段参数值里包含了 `/` 与 `..` | 运行 `cargo run -- routes` 核对 `name` 列；多段路径改用 `{*rest}` 通配段 |
| 配了 `deprecated` / `sunset` 后启动失败 | `sunset` 时间早于 `deprecated`，或把 WebSocket 路由放进了弃用分组 | 修正时间先后顺序，将 WebSocket 路由移出弃用 `group` |

## 参考

- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：命名路由、资源路由与 API 弃用响应头的规格定义
- [HTTP 路由](02-http.md)：`Router`、`MethodRoute` 与分组路由基础
- [Session 会话锁](../../crates/plugins/docs/SESSION.md#会话锁)：`session_block` 的租约参数与错误码说明
