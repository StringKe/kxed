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

/// 扣款被拒时直接进死信，等运维重放。
#[task(dead_letter)]
pub(crate) struct ChargeCard {
    order: u64,
}

impl NormalTask for ChargeCard {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Err(AppErr::conflict(format!("order {} was declined", self.order)))
    }
}

pub(crate) async fn charge(ctx: AppCtx, Path(order): Path<u64>) -> Result<String, AppErr> {
    let handle = ctx.submit(ChargeCard { order }, TaskOptions::default()).await?;
    Ok(format!("{}\n", handle.id()))
}

/// 先列完再重放：重放出的 Task 再次失败时以更晚的时刻进入死信，边列边放会把它们也算进这一轮。
pub(crate) async fn replay_dead_letters(ctx: AppCtx) -> kxed::Result<Vec<kxed::TaskId>> {
    let service = ctx.require_state::<kxed::TaskService>()?;
    let mut dead = Vec::new();
    let mut after = None;
    loop {
        let query = kxed::DeadLetterQuery {
            identity: None,
            after,
            limit: 256,
        };
        let page = service.dead_letters(query).await?;
        dead.extend(page.letters.iter().map(|letter| letter.id));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let mut replayed = Vec::with_capacity(dead.len());
    for id in dead {
        replayed.push(service.requeue_dead(id).await?);
    }
    Ok(replayed)
}

/// 服务进程里同一个命令体挂成运维路由。
pub(crate) async fn replay(ctx: AppCtx) -> Result<String, AppErr> {
    let replayed = replay_dead_letters(ctx)
        .await
        .map_err(|error| AppErr::from(error.to_string()))?;
    Ok(format!("{}\n", replayed.len()))
}
```

`src/main.rs`：

```rust
mod commands;

use kxed::prelude::*;

#[kxed::tokio::main]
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
                .run_command(ConfigLoader::new(), commands::replay_dead_letters)
                .await?;
            println!("replayed {} dead letters", replayed.len());
            Ok(())
        }
        _ => app.run().await,
    }
}
```

迁移、seed、死信重放和手动提交 Task 这类命令与服务进程共用同一份配置和同一个 Task 存储，但不能像服务进程那样领取 Task、扫描 Cron、承载 Resident 或加入集群。在 main 里按命令行参数分支，命令分支调用 `App::run_command(loader, command)`，其余情况照常 `run()`。

## 验证

服务进程刚启动时没有死信，运维路由调用同一个命令体，重放 0 条：

```bash exec
curl --fail -X POST http://127.0.0.1:8080/dead-letters/replay
```

预期输出：

```text output
0
```

命令分支在另一个终端运行。服务进程领取 `POST /charges/{order}` 提交的扣款、把它放进死信之后，`cargo run -- replay-dead-letters` 把它重放成一个新 Task，打印 `replayed 1 dead letters` 后退出。

## 命令进程改写的配置

`run_command` 在 `loader` 之上改写这些键再启动：`tasks.execution.enabled`、`tasks.scheduling.enabled`、`residents.hosting.enabled`、`server.public.enabled` 为 `false`；`fabric.seeds` 置空，`fabric.placement.expected_nodes` 与 `quorum` 为 1；Fabric 与 HTTP 绑定 `127.0.0.1:0`；不开运维端口，不写 `server.addr_file`。

`App::cron` 的声明在命令进程里不排程，`App::http_bind`、`ws_bind`、`management_bind` 被忽略。`command` 收到 `AppCtx`，从中取 `TaskService` 等运行期 state；它返回后入口停机，命令失败时先停机再返回命令的错误。命令进程提交的 Task 与排下的 Cron 写进共享存储，由服务进程执行。

## 配置与 plugin

`run_command` 自己加载配置，所以命令分支的 `App` 不调用 `runtime_config`。服务进程在 main 里读过的应用 section，命令分支没有读，要用 `kxed::config_section!(AppConfig)` 登记，否则 `config.strict` 下启动报未认领的 namespace。

`KXED_CONFIG_CHECK=1` 时它只按改写后的配置打印预检报告并退出，不执行命令，结论见 [配置预检](../CONFIGURATION.md#配置预检)。应用注册的 plugin 照常启动，带后台工作的 plugin（例如 Search 的同步 relay）由应用决定是否在命令分支里注册。

## 参考

- [plugin-stack 示例的管理命令](../../examples/plugin-stack/README.md#管理命令)：`compose()` 给出服务进程与命令共用的路由与 plugin 组合，带测试
- [task-queues 示例](../../examples/task-queues/README.md#运行)：`src/command.rs` 按 identity 过滤死信再重放
- [死信、优先级与队列](04-tasks.md#死信优先级与队列)
