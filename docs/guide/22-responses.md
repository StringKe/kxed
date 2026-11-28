# 响应进阶

本篇用 `Etagged` 为 JSON 接口自动协商 304 缓存，并用 `after_response` 把收尾动作推迟到响应发出之后。适合需要节省重复传输流量或缩短接口响应耗时的场景。

## 编写示例服务

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)。

第 1 步，新建 `Cargo.toml`：

```toml
[package]
name = "guide-responses"
version = "0.0.2-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.2-alpha"
```

第 2 步，实现价格接口 `/prices/{sku}` 与下单接口 `/orders`，写 `src/main.rs`：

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
    ctx.after_response(|ctx| async move {
        ctx.require_state::<Receipts>()?.0.fetch_add(1, Ordering::Relaxed);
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

## 验证

在工程目录运行 `cargo run`，另开终端测试 ETag 条件请求与下单后置回执（[阅读约定](README.md#怎么读)）：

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

- 首次请求 `/prices/tea` 返回 `200` 与 `W/"..."` 弱 ETag；再次用 `GET` 或 `HEAD` 带上相同 `If-None-Match` 返回无响应体的 `304`，传入过期值 `W/"stale"` 则重新返回 `200`。
- `POST /orders` 立即返回 `accepted`，随后后置闭包将回执计数更新为 `1`。

## ETag 与 304

把返回值从 `Json<T>` 换成 `Etagged<T>` 即可开启条件缓存协商：

- **多实例一致摘要**：框架将返回值序列化为 JSON 后计算 blake3 摘要并冠以 `W/` 前缀，无论是否开启响应压缩或部署多少个实例，相同内容算出的 ETag 完全一致。
- **304 命中规则**：仅对 `GET` 与 `HEAD` 请求检查 `If-None-Match`（忽略弱强前缀差异，`*` 匹配任意值）。命中时状态码改为 304 并清空响应体，移除 `Content-Type` 与 `Content-Length`，同时保留 `ETag`、`Vary`、`Cache-Control` 与 `Set-Cookie`。

> [!TIP]
> `Etagged` 节省的是网络下行传输，handler 本身的查库与 JSON 序列化仍会执行。如果数据表自带版本号或更新时间列、希望连查库也省去，可在 handler 内自行读取 `If-None-Match` 比对并直接返回 `StatusCode::NOT_MODIFIED`（手写的 `ETag` 头框架不会代为改写 304）。

## 响应后执行

`ctx.after_response(|ctx| async move { .. })?` 把不阻塞客户端的收尾逻辑放到响应写完之后运行。它与后台持久任务 `Task` 的分工如下：

| 对比维度 | `ctx.after_response(..)` | `ctx.submit(task)`（[后台任务](04-tasks.md)） |
| --- | --- | --- |
| 运行位置 | 当前 HTTP 进程内存直接顺序执行 | 持久化入库，由工作池调度执行 |
| 崩溃与重试 | 进程崩溃即丢失，失败只记 warn 日志不重试 | 进程重启不丢，支持退避重试与死信队列 |
| 适用场景 | 刷新本地缓存、写非关键统计、轻量异步通知 | 扣款对账、发交易邮件、出站 webhook 等不可丢任务 |

使用 `after_response` 时需注意四点边界：

- **独立上下文与读写分离**：闭包拿到继承了 request id、登录身份和客户端 IP 的新 `ctx`，超时从闭包启动起按 `server.http.handler_timeout` 重新计时。新 `ctx` 不继承主库 sticky 标记，开启读写分离时若要读取刚写入的数据，请调主库 `ctx.db()` 而非 `ctx.read_db()`。
- **主请求失败自动跳过**：当 handler 返回 5xx、超时或发生 panic 时，已登记的后置闭包直接丢弃不执行；返回 2xx/3xx/4xx 时照常执行。
- **调用次数与上下文限制**：单次 HTTP 请求最多登记 16 个闭包，超出返回 500 `http_after_response_exceeded`；在 Task、Cron、Event 或 WebSocket 中调用返回 500 `http_after_response_unsupported`。
- **优雅停机排空**：收到停机信号时进程会等待进行中的后置闭包跑完，超过排空时限被强行取消时会在停机日志记录 `cancelled 1 after_response task(s)`。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 带上 `If-None-Match` 仍返回 `200` 而非 `304` | 请求方法不是 `GET`/`HEAD`，或 handler 手工写了 `ETag` 头而非返回 `Etagged<T>` | 读取接口统一返回 `Etagged<T>`，让框架自动完成摘要比对与 `304` 改写 |
| `after_response` 里查不到主请求刚写入的行 | 开启了数据库读写分离，后置闭包的新 `ctx` 不继承主库 sticky 标记 | 在后置闭包内显式调主库 `ctx.db()?` 而非只读从库 `ctx.read_db()?` |
| 调 `ctx.after_response` 返回 `500` `http_after_response_unsupported` | 在后台 Task、Cron、Event 或 WebSocket 上下文里调用了 HTTP 专属后置钩子 | 非 HTTP 上下文直接顺序执行收尾逻辑，或改用 `ctx.submit(task)` 异步入队 |

## 参考

- [SPEC 第 1.1 节](../SPEC.md#11-能力边界)：动态响应 ETag 与响应后执行的合同细则
- [HTTP 路由](02-http.md)：handler 返回值、提取器与 `AppCtx` 基础用法
