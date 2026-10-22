# 响应进阶

本篇让 JSON 响应带 ETag，数据没变时回 304；再把发回执这类收尾工作放到响应发出之后执行。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-responses"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

`src/main.rs`：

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
    let receipts = ctx.require_state::<Receipts>()?;
    ctx.after_response(async move {
        receipts.0.fetch_add(1, Ordering::Relaxed);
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

`Etagged(value)` 与 `Json(value)` 一样把值序列化成 JSON，另外按序列化后的 body 算出弱 ETag 写进响应头。`ctx.after_response(..)` 登记的 future 等 `accepted` 发给客户端之后才执行，客户端不等它。

## 验证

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

预期输出：

```text output
W/"
200
304
304
200
accepted
receipts sent: 1
```

## ETag 与 304

ETag 是序列化后 body 的 blake3 摘要，带 `W/` 前缀，表示语义相同即可复用，压缩前后共用同一个值。同一份数据得到同一个 ETag，多个进程算出的也相同，负载均衡换了进程照样命中。

GET 与 HEAD 请求的 `If-None-Match` 列出这个值（逐项比较，`W/` 前缀不参与比较，`*` 匹配任何值）时，框架把响应改成 304：不带 body，保留 `ETag`、`Vary`、`Cache-Control` 与 `Set-Cookie` 等头，去掉 `Content-Type` 与 `Content-Length`。不命中时照常 200。其他方法不做这项判定，带 `If-None-Match` 的 POST 照常执行并返回 200。

handler 仍然每次执行并序列化，304 省的是传输与客户端解析，不省查库。数据有版本列或修改时刻时，可以自己比较请求头 `If-None-Match` 并直接返回 `StatusCode::NOT_MODIFIED`，连查询也省掉；handler 手写的 `ETag` 头框架不做比较。

## 响应后执行

`ctx.after_response(future)?` 对应 Laravel 的 `defer`：响应 body 写完（或客户端断开）之后，本进程按登记顺序执行这个请求登记的 future。future 返回 `Err` 时框架写一条 warn 日志，带 status 与 code，不带 message；panic 计入 handler panic。

响应是 5xx、handler 超时或 panic 时，登记的 future 被丢弃，不执行；4xx 照常执行。每个请求至多登记 16 个，第 17 个返回 500 `http_after_response_exceeded`。只有 HTTP handler 能登记：Task、Cron、Event 订阅与 WebSocket 连接上的上下文，以及响应已经产生之后的调用，返回 500 `http_after_response_unsupported`。

停机时 HTTP drain 等这些 future 跑完，graceful 窗口到期时与连接一起取消。进程崩溃或被强杀时它们直接丢失，也没有重试。要求不丢、要重试或要换个进程执行的工作提交 Task：`ctx.submit(task).await?`，见 [后台任务](04-tasks.md)。

## 参考

- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：动态响应 ETag 与响应后执行的合同
- [HTTP 路由](02-http.md)：handler 的返回值、`Json` 与上下文的方法
