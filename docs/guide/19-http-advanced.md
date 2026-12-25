# 路由与响应进阶

用一组文章路由演示怎样生成链接并通知客户端迁移旧地址。再通过查价和下单，分别验证缓存协商与响应后执行。

## 编写路由与响应示例

新建 `Cargo.toml`。

```toml
[package]
name = "guide-http-advanced"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/handlers.rs`。首页和文章列表按路由名生成相对地址，价格接口用 `Etagged` 包装 JSON。下单接口登记一个回调，在响应写完后增加回执计数。文章写操作只返回演示文本，下单也不会保存订单或发送真实回执。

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

运行 `cargo run`，另开终端按顺序执行下面的命令。保留同一个终端，后面的条件请求要复用第一次查价时保存的 `tag`。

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

新启动的服务第一次执行这组命令时，预期输出如下。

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

先看路径和方法。列表生成的 `first%20post` 到详情接口时应还原成 `first post`。`PATCH` 命中 `update`，`POST` 命中 `store` 并返回 201。`DELETE` 到达已有路径，但本例没有注册 `destroy`，所以应返回 405。

再看连续三次条件请求。命令只打印标签的前三个字符 `W/"`，实际发送的是完整标签。`GET` 和 `HEAD` 命中时都应返回 304。换成 `W/"stale"` 后应返回 200，客户端用新正文和标签替换缓存。

最后的 `accepted` 说明处理函数接受了请求。`/receipts` 读取的是进程内计数，回调可能稍后才完成。若第一次读到 0，先重读 `/receipts`。再次提交 `POST /orders` 会新增一条回调，无法用它判断上一次是否完成。

## 命名路由、资源路由与弃用头

`router.resource("posts", ..)` 只为传给 `ResourceRoutes` 的动作注册路径和名称。下表列出可选动作，路由名在整个应用内必须唯一。

| 动作方法 | HTTP 方法与路径 | 自动注册的路由名 |
| --- | --- | --- |
| `index` / `store` | `GET /posts`、`POST /posts` | `posts.index`、`posts.store` |
| `create` / `edit` | `GET /posts/create`、`GET /posts/{id}/edit` | `posts.create`、`posts.edit` |
| `show` / `update` / `destroy` | `GET`、`PUT`/`PATCH`、`DELETE /posts/{id}` | `posts.show`、`posts.update`、`posts.destroy` |

传给 `route_url` 的参数应是原始值，例如 `first post`。方法会按路径段编码，调用前再做一次百分号编码会改变最终地址。要检查当前应用到底注册了哪些名称，运行 `cargo run -- routes`。

`deprecated(since)` 和 `sunset(at)` 只给旧分组的响应添加时间提示。对比 `/v1/posts` 和 `/posts` 的响应头，只有前者应出现 `Deprecation` 与 `Sunset`。到期后路由仍在，应用需要在确认调用方完成迁移后移除旧路由。

## ETag 缓存协商与响应后执行

`Etagged<T>` 先把响应序列化成 JSON，再根据正文计算弱标签。框架在生成响应后比较 `If-None-Match`。命中时省去响应体传输，处理函数和查价逻辑仍会运行。需要减少数据库查询时，应另外缓存查询结果。

`ctx.after_response` 按登记顺序在本进程执行。响应为 5xx 时跳过，回调自身失败只记日志，客户端收不到新的错误响应。进程崩溃或停机等待超时也可能丢失工作。访问统计可以接受这种取舍，需要可靠投递的回执应在返回成功前交给[持久化任务](10-tasks.md#提交与结果)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 启动提示路由名重复 | 在 `/v1` 与 `/v2` 两个分组里都调了 `.resource("posts", ..)` 导致 `posts.*` 冲突 | 旧版本分组改用 `.route(..)` 指定带前缀的独立路由名（如 `"v1.posts.index"`） |
| 调 `ctx.route_url` 返回 `500` `http_route_not_found` | 路由名或占位符不匹配，单段参数为空、含 `/` 或等于 `.`、`..` | 核对已注册的路由名和参数名。确需多段路径时，使用 `{*rest}`，每段仍须非空且不能是 `.` 或 `..` |
| 带上 `If-None-Match` 仍返回 `200` | 请求不是 `GET`/`HEAD`，或手写了 `ETag` 头而非返回 `Etagged<T>` | 读取接口统一返回 `Etagged<T>` 交由框架自动协商 `304` |
| `after_response` 内查不到刚写入的数据 | 开启了读写分离，后置闭包新 `ctx` 未继承主库 sticky 标记 | 在后置闭包内显式使用主库 `ctx.db()?` 而非 `ctx.read_db()?` |

继续阅读 [SPEC 第 1.1 节](../reference/SPEC.md#11-能力边界)、[HTTP 路由](18-http.md)、[Session 会话锁](../../crates/plugins/docs/SESSION.md#会话锁)。
