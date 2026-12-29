# 四段短例

代码摘自 kxed 里参与编译的源码和手册。应用经主包引入时，`kxed_core::X` 与 `kxed_plugins::X` 改写成 `kxed` 下的对应路径，见 `docs/reference/CAPABILITIES.md`。

## 事务重放

闭包遇到 503 `database_busy` 时整段重跑，最多 `attempts` 次。闭包要能反复执行，输入在闭包里 `clone` 后再 `move` 进 `async` 块。`ctx.transaction` 来自 `kxed::prelude`。

<!-- 不编译：摘自 examples/plugin-stack/src/notes/edit.rs，批量写入放在一个事务里 -->
```rust,ignore
ctx.transaction(3, |txn| {
    let titles = input.titles.clone();
    async move {
        let mut notes = Vec::with_capacity(titles.len());
        for title in titles {
            let note = draft(title)?.insert(&*txn).await?;
            notes.push(NoteView::from(note));
        }
        Ok::<_, AppErr>(notes)
    }
})
.await
```

闭包外不再套 `for` 循环。发请求、发通知放在 `.await` 成功之后。要和事务一起提交的后台任务用 `.within(&txn)`。

## 单实例周期任务

周期任务写成 `#[task]`，在装配时登记计划。

<!-- 不编译：摘自 docs/guide/11-cron.md，任务模块 -->
```rust,ignore
use kxed::prelude::*;

#[derive(Serialize, Deserialize)]
pub(crate) struct Heartbeat;

#[task]
impl NormalTask for Heartbeat {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        kxed::metrics::counter!("chat_heartbeats_total").increment(1);
        Ok(())
    }
}
```

<!-- 不编译：摘自 docs/guide/11-cron.md，入口每 5 秒触发一次 -->
```rust,ignore
mod jobs;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new().cron("0/5 * * * * *", jobs::Heartbeat).run().await
}
```

- 上面的写法只在单进程内触发。多实例只跑一份要持久任务存储：开 `task-sqlite`、`task-postgres`、`task-mysql` 或 `task-redis`，各实例连同一份。装配见 `examples/task-queues/src/main.rs` 和 `crates/runtime/docs/TASK-STORAGE.md`。
- 上一轮没跑完时默认照常触发。要跳过，用 `App::crons` 登记并链式写 `.overlap(CronOverlap::Skip)`。
- 停机错过的多次触发默认合并成一次（`CronMisfire::Latest`）。
- 计划有了就不需要租约和续期代码。

## 出站请求与公网限制

地址来自用户、租户或第三方回传时，先调 `HttpClient::only_public_targets`。它按解析结果拦内网地址，重定向逐跳再查。

<!-- 不编译：摘自 examples/livecell-foundation/src/upload.rs，按用户给的地址抓图片 -->
```rust,ignore
// 地址来自用户输入，只允许公网目标。
let http = http.only_public_targets();
```

<!-- 不编译：摘自 examples/livecell-foundation/src/upload.rs，限制正文大小并要求 2xx -->
```rust,ignore
let image = http
    .get(&request.url)
    .max_response_bytes(MAX_UPLOAD_BYTES)
    .send()
    .await
    .and_then(HttpResponse::error_for_status)
    .map_err(|_| LiveError::invalid("the image could not be downloaded"))?;
```

在 handler 或任务里写成 `ctx.http()?.only_public_targets()`。需要重试时加 `.retry(..)`，POST 还要上游支持去重并调 `.idempotent()`。测试用 `HttpFake`。

## 写接口幂等

`IdempotencyLayer` 是路由层，只包住挂在同一个 `Router` 上的路由。它要应用的 `Cache`，所以在插件的 `start` 里挂路由。

<!-- 不编译：摘自 crates/core/docs/PLUGIN.md，插件在 start 里挂路由 -->
```rust,ignore
async fn start(&mut self, ctx: PluginRun) -> PluginResult {
    ctx.http_transform(HttpStage::ApplicationHooks, |graphs| {
        graphs.merge_main(
            Router::new()
                .route("/mail/health", get(mail_health))
                .route("/mail/send", post(mail_send)),
        )
    })
}
```

<!-- 不编译：摘自 crates/plugins/src/cache/idempotency/tests.rs，给一组写路由套幂等层 -->
```rust,ignore
.layer(idempotency(
    cache,
    IdempotencyConfig::new()
        .with_ttl(DEFAULT_IDEMPOTENCY_TTL)
        .with_in_flight_ttl(DEFAULT_IN_FLIGHT_TTL),
));
```

接法分三步：

1. 插件的 `declare` 里写 `declaration.require::<CachePlugin>()`，保证缓存先就绪。
2. `start` 里用 `ctx.require_state::<Cache>()?` 取缓存，`(*cache).clone()` 传给 `idempotency`。
3. 需要去重的写路由单独建一个 `Router`，套上层后再 `merge_main`。

行为：

- 同键同内容返回首次响应并带 `Idempotency-Replayed: true`。同键不同内容返回 409 `idempotency_conflict`。
- 默认不带键就照常执行，要强制带键用 `with_require_key(true)`。
- 默认不保存 5xx。多实例要用共享缓存后端。
- 扣款、发货这类写入仍在业务表上加唯一键，用 `seaorm::is_unique_violation` 认重复。
- 写接口只是提交后台任务时，不用这一层：提取 `IdempotencyKeyHeader`，交给 `ctx.submit(task).maybe_key(..)`。
