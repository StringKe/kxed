# 管理命令

本篇写一个一次性管理命令 `replay-dead-letters`：它与服务进程共用配置和 Task 存储，重放全部死信后退出。

## 写代码

新建 `Cargo.toml`：

```toml
[package]
name = "guide-commands"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git" }
```

新建 `src/commands.rs`：

```rust
use kxed::prelude::*;
use kxed::task::{DeadLetterCursor, DeadLetterQuery, TaskId, TaskService};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 扣款被拒时直接进死信，等运维重放。
#[derive(Deserialize, Serialize)]
pub(crate) struct ChargeCard {
    order: u64,
}

#[task(dead_letter)]
impl NormalTask for ChargeCard {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::conflict(format!("order {} was declined", self.order)))
    }
}

pub(crate) async fn charge(ctx: AppCtx, Path(order): Path<u64>) -> Result<String, AppErr> {
    let handle = ctx.submit(ChargeCard { order }).await?;
    Ok(format!("{}\n", handle.id()))
}

/// 逐页重放全部死信；`before` 固定为开始时刻，重放出的 Task 再次失败时不会算进这一轮。
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> Result<Vec<TaskId>, AppErr> {
    let service = ctx.require_state::<TaskService>()?;
    let mut query = DeadLetterQuery {
        before: Some(SystemTime::now()),
        ..DeadLetterQuery::default()
    };
    let mut replayed = Vec::new();
    loop {
        let page = service.requeue_dead_letters(query.clone()).await?;
        replayed.extend(page.requeued.into_iter().map(|(_, task)| task));
        match page.next {
            Some(next) => query.after = Some(next),
            None => return Ok(replayed),
        }
    }
}

/// 一轮重放的位置：第一次请求不带参数，之后原样带上一次响应的 `next`。
#[derive(Deserialize, Serialize)]
pub(crate) struct ReplayFrom {
    before_ms: Option<u64>,
    after_ms: Option<i64>,
    after_id: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Replayed {
    replayed: usize,
    failed: usize,
    next: Option<ReplayFrom>,
}

/// 运维路由每次请求只重放一页，耗时远小于 `server.http.handler_timeout`；`next` 为 `null` 时这一轮已处理完。
pub(crate) async fn replay(
    ctx: AppCtx,
    Query(from): Query<ReplayFrom>,
) -> Result<Json<Replayed>, AppErr> {
    let service = ctx.require_state::<TaskService>()?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let before_ms = from.before_ms.unwrap_or(u64::try_from(now.as_millis()).unwrap_or(u64::MAX));
    let after = match (from.after_ms, from.after_id) {
        (Some(dead_unix_millis), Some(id)) => Some(DeadLetterCursor {
            dead_unix_millis,
            id: id.parse::<TaskId>()?,
        }),
        (None, None) => None,
        _ => return Err(AppErr::bad_request("after_ms and after_id go together")),
    };
    let query = DeadLetterQuery {
        before: Some(UNIX_EPOCH + Duration::from_millis(before_ms)),
        after,
        ..DeadLetterQuery::default()
    };
    let page = service.requeue_dead_letters(query).await?;
    let next = page.next.map(|cursor| ReplayFrom {
        before_ms: Some(before_ms),
        after_ms: Some(cursor.dead_unix_millis),
        after_id: Some(cursor.id.to_string()),
    });
    Ok(Json(Replayed {
        replayed: page.requeued.len(),
        failed: page.failed.len(),
        next,
    }))
}
```

`src/main.rs`：

```rust
mod commands;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let app = App::new()
        .version(env!("CARGO_PKG_VERSION"))
        .routes(|router| {
            router
                .route("/charges/{order}", post(commands::charge))
                .route("/dead-letters/replay", post(commands::replay));
        });
    match std::env::args().nth(1).as_deref() {
        Some("replay-dead-letters") => {
            let replayed = app
                .run_command(|ctx| async move { Ok(commands::replay_dead_letters(ctx).await?) })
                .await?;
            println!("replayed {} dead letters", replayed.len());
            Ok(())
        }
        _ => app.run().await,
    }
}
```

迁移、seed、死信重放和手动提交 Task 这类命令与服务进程共用配置和 Task 存储，但不领取 Task、不扫描 Cron、不承载 Resident、不加入集群。`main` 按命令行参数分支：命令分支调用 `app.run_command(command)`，其余情况照常 `run()`。

## 验证

服务进程刚启动时没有死信，运维路由重放 0 条：

```bash exec
curl --fail -X POST http://127.0.0.1:8080/dead-letters/replay
```

预期输出：

```text output
{"replayed":0,"failed":0,"next":null}
```

命令分支在另一个终端运行。服务进程执行完 `POST /charges/{order}` 提交的扣款、把它放进死信之后，`cargo run -- replay-dead-letters` 把它重放成一个新 Task，打印 `replayed 1 dead letters` 后退出。

## 命令进程的行为

`run_command` 在 App 的同一份配置上关掉 Task 执行、Cron 扫描、Resident 托管与公开连接，不加入集群，监听只开在回环的随机端口。`App::cron` 的声明在命令进程里不排程。

`command` 收到 `AppCtx`，从中取 `TaskService` 等运行期 state；它返回后入口停机，命令失败时先停机再返回命令的错误。命令体返回 `Result<_, AppErr>`：运维路由直接 `?`，存储暂不可用时照样是带 `Retry-After` 的 503；命令分支的闭包 `Ok(..?)` 把它转成 `kxed::Result`。命令进程提交的 Task 写进共享存储，由服务进程执行。

应用的 `#[derive(ConfigSection)]` section 编入 binary 就认领自己的 namespace，命令分支不用另外读。应用注册的 plugin 照常启动，带后台工作的 plugin（例如 Search 的同步 relay）由应用决定是否在命令分支里注册。

`KXED_CONFIG_CHECK=1` 时命令分支只按改写后的配置打印预检报告并退出，不执行命令，结论见 [配置预检](../CONFIGURATION.md#配置预检)。入口改写的完整键表见 [SPEC 的能力边界](../SPEC.md#11-能力边界)。

## 命令进程里各能力的结局

命令进程不接公开连接、不加入集群，所以写共享存储的能力有效，依赖在线连接或集群视图的能力只看到命令进程自己：

| 调用 | 结局 |
|---|---|
| `ctx.submit(task)`、`TaskService` 的死信与 Cron 管理 | 有效：写进 `tasks.storage.url` 的共享存储，由服务进程执行 |
| `ctx.emit(event)` | durable 订阅者各得到一条持久 Task，由服务进程执行；缺省与 `every_process` 订阅者只在命令进程本机执行，不到服务进程 |
| `ctx.push(uid, event)` | 返回 `Ok(false)`：命令进程没有任何连接 |
| `ctx.broadcast(topic, event)` | 没有投递对象，返回 `Ok`，没有人收到 |
| `is_online`、`online_count`、`topic_members` | 空视图：`false`、0 与空列表 |

要从命令里通知在线用户，提交一个 Task，在它的 `run` 里 `push` 或 `broadcast`，由服务进程执行。

## 参考

- [plugin-stack 示例的管理命令](../../examples/plugin-stack/README.md#管理命令)：服务进程与命令共用路由与 plugin 组合，带测试
- [task-queues 示例](../../examples/task-queues/README.md#运行)：`src/command.rs` 只重放一种 Task 的死信
- [死信、优先级与队列](04-tasks.md#死信优先级与队列)
