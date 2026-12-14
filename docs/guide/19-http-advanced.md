# 路由与响应进阶

按路由名生成 URL，检查旧接口的弃用响应头，再用 ETag 验证浏览器能否复用缓存。

## 编写路由与响应示例

新建 `Cargo.toml`。

```toml
[package]
name = "guide-http-advanced"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/handlers.rs`，实现按名反查路由、文章资源接口、带自动 ETag 的价格接口与响应后异步记账。

```rust
use kxed::http::Etagged;
use kxed::prelude::*;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Default)]
pub(crate) struct Receipts(AtomicU64);

#[derive(Serialize)]
pub(crate) struct Price {
    sku: String,
    cents: u64,
}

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

pub(crate) async fn price(Path(sku): Path<String>) -> Etagged<Price> {
    Etagged(Price { sku, cents: 1999 })
}

pub(crate) async fn order(ctx: AppCtx) -> Result<&'static str, AppErr> {
    ctx.after_response(|ctx| async move {
        ctx.require_state::<Receipts>()?.0.fetch_add(1, Ordering::Relaxed);
        Ok(())
    })?;
    Ok("accepted\n")
}

pub(crate) async fn receipts(ctx: AppCtx) -> Result<String, AppErr> {
    let sent = ctx.require_state::<Receipts>()?.0.load(Ordering::Relaxed);
    Ok(format!("receipts sent: {sent}\n"))
}
```

新建 `src/main.rs`，挂载命名首页、`posts` 资源路由、`/v1` 弃用分组、价格缓存接口与下单回执路由。

```rust
mod handlers;

use kxed::http::ResourceRoutes;
use kxed::prelude::*;
use std::time::{Duration, SystemTime};

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .provide(handlers::Receipts::default())
        .routes(|router| {
            router
                .route("/", get(handlers::home).name("home"))
                .resource(
                    "posts",
                    ResourceRoutes::new()
                        .index(handlers::index)
                        .store(handlers::store)
                        .show(handlers::show)
                        .update(handlers::update),
                )
                .group("/v1", |v1| {
                    v1.deprecated(SystemTime::UNIX_EPOCH + Duration::from_secs(1_767_225_600))
                        .sunset(SystemTime::UNIX_EPOCH + Duration::from_secs(1_798_761_600))
                        .route("/posts", get(handlers::index));
                })
                .route("/prices/{sku}", get(handlers::price))
                .route("/orders", post(handlers::order))
                .route("/receipts", get(handlers::receipts));
        })
        .run()
        .await
}
```

## 验证

运行 `cargo run`，另开终端检查地址编码、资源路由、响应头和缓存命中。

```bash exec
curl --fail http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/posts
curl --fail http://127.0.0.1:8080/posts/first%20post
curl --fail -X PATCH http://127.0.0.1:8080/posts/7
curl --silent --output /dev/null --write-out '%{http_code}\n' -X POST http://127.0.0.1:8080/posts
curl --silent --output /dev/null --write-out '%{http_code}\n' -X DELETE http://127.0.0.1:8080/posts/7
curl --silent --include http://127.0.0.1:8080/v1/posts | tr -d '\r' | grep -i -E '^(deprecation|sunset):'
url=http://127.0.0.1:8080/prices/tea
tag=$(curl --silent --include "$url" | tr -d '\r' | sed -n 's/^[Ee][Tt]ag: //p')
echo "$tag" | cut -c1-3
curl --silent --output /dev/null --write-out '%{http_code}\n' --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --head --header "If-None-Match: $tag" "$url"
curl --silent --output /dev/null --write-out '%{http_code}\n' --header 'If-None-Match: W/"stale"' "$url"
curl --fail --silent -X POST http://127.0.0.1:8080/orders
curl --fail --silent http://127.0.0.1:8080/receipts
```

预期输出如下。

```text output
see /posts
posts, first at /posts/first%20post
post first post
updated 7
201
405
deprecation: @1767225600
sunset: Fri, 01 Jan 2027 00:00:00 GMT
W/"
304
304
200
accepted
receipts sent: 1
```

## 命名路由、资源路由与弃用头

`router.resource("posts", ResourceRoutes::new()..)` 按以下约定展开标准 REST 路径与全局唯一路由名：

| 动作方法 | HTTP 方法与路径 | 自动注册的路由名 |
| --- | --- | --- |
| `index` / `store` | `GET /posts`、`POST /posts` | `posts.index`、`posts.store` |
| `create` / `edit` | `GET /posts/create`、`GET /posts/{id}/edit` | `posts.create`、`posts.edit` |
| `show` / `update` / `destroy` | `GET`、`PUT`/`PATCH`、`DELETE /posts/{id}` | `posts.show`、`posts.update`、`posts.destroy` |

`route_url` 会编码路径参数。对即将停用的接口加 `deprecated(since)`，客户端可从响应头识别弃用时间。

## ETag 缓存协商与响应后执行

`Etagged<T>` 生成校验标记。再次请求时带上 `If-None-Match`，未变更时应得到 `304`。
`ctx.after_response` 适合记录访问统计等短操作。需要持久保存、失败重试时使用[后台任务](10-tasks.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示路由名重复 | 在 `/v1` 与 `/v2` 两个分组里都调了 `.resource("posts", ..)` 导致 `posts.*` 冲突 | 旧版本分组改用 `.route(..)` 指定带前缀的独立路由名（如 `"v1.posts.index"`） |
| 调 `ctx.route_url` 返回 `500` `http_route_not_found` | 路由名拼错、缺少占位符参数，或单段参数含 `/` 与 `..` | 运行 `cargo run -- routes` 核对 `name` 列，多段参数改用 `{*rest}` |
| 带上 `If-None-Match` 仍返回 `200` | 请求不是 `GET`/`HEAD`，或手写了 `ETag` 头而非返回 `Etagged<T>` | 读取接口统一返回 `Etagged<T>` 交由框架自动协商 `304` |
| `after_response` 内查不到刚写入的数据 | 开启了读写分离，后置闭包新 `ctx` 未继承主库 sticky 标记 | 在后置闭包内显式使用主库 `ctx.db()?` 而非 `ctx.read_db()?` |

继续阅读 [SPEC 第 1.1 节](../reference/SPEC.md#11-能力边界)、[HTTP 路由](18-http.md)、[Session 会话锁](../../crates/plugins/docs/SESSION.md#会话锁)。
