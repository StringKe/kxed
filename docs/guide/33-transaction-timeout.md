# 确认超时事务的回滚结果

先提交一笔写入，再让第二笔在写入后超时。用 SQLite 读取最终数据，区分调用超时和回滚完成。

## 创建工程

本篇需要包含 `transaction_for` 的源码。仓库根目录运行 `cargo xtask guide-check --only docs/guide/33-transaction-timeout.md` 可直接验证。手工接入前先核对[依赖来源](README.md#怎么读)。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-transaction-timeout"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["seaorm-sqlite"] }
```

新建 `src/main.rs`。每次请求都使用单独的内存数据库，避免影响已有数据。第二次写入后主动挂起事务体，直到框架的预算耗尽。

```rust
use kxed::plugins::seaorm::{
    sea_orm::{ConnectionTrait, Database, DbBackend, Statement},
    transaction_for, TimedTransactionError, TimeoutPhase,
};
use kxed::prelude::*;
use std::time::Duration;

async fn verify() -> Result<String, AppErr> {
    let db = Database::connect("sqlite::memory:").await?;
    db.execute_unprepared("CREATE TABLE notes (body TEXT NOT NULL)").await?;

    transaction_for(&db, Duration::from_secs(2), |txn| async move {
        txn.execute_unprepared("INSERT INTO notes VALUES ('saved')").await?;
        Ok(())
    }).await?;

    let outcome = transaction_for(&db, Duration::from_millis(500), |txn| async move {
        txn.execute_unprepared("INSERT INTO notes VALUES ('pending')").await?;
        std::future::pending::<Result<(), AppErr>>().await
    }).await;
    let confirmation = match outcome {
        Err(TimedTransactionError::TimedOut { phase: TimeoutPhase::Body, rollback }) => {
            rollback.await
        }
        Err(other) => return Err(other.into()),
        Ok(()) => return Err(AppErr::conflict("unexpected commit")),
    };

    let query = Statement::from_string(DbBackend::Sqlite, "SELECT body FROM notes");
    let rows = db.query_all_raw(query).await?;
    let bodies = rows.iter()
        .map(|row| row.try_get::<String>("", "body"))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("{confirmation:?} {}\n", bodies.join(",")))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.post("/verify", verify);
        })
        .run()
        .await
}
```

## 验证

在工程目录运行 `cargo run`。另开终端执行请求。

```bash exec
curl -fsS -X POST http://127.0.0.1:8080/verify
```

```text output
Confirmed saved
```

`Confirmed` 来自回滚句柄，`saved` 来自事务结束后的独立查询。如果出现 `pending`，第二笔数据仍然可见，检查就应失败。按 `Ctrl-C` 结束服务。

## 换成生产数据库时

这次超时发生在 SQL 语句完成之后，验证的是事务体回滚。SQLite 不支持通过另一条控制连接取消服务端语句。

| 观察到的结果 | 接下来做什么 |
| --- | --- |
| `TimeoutPhase::Begin` 或 `Body` | 记录失败阶段。需要知道连接清理结果时等待 `RollbackHandle`，把清理时间计入调用方的响应预算 |
| `TimeoutPhase::Commit` | 提交可能已生效。用业务幂等键查询最终状态，再决定是否重试 |
| `RollbackHandle` 返回 `TimedOut` 或 `Isolated` | 连接被丢弃。核对会话终止和数据库锁状态，不能按已确认回滚处理 |
| TiDB 中断正在执行的语句 | 即使 `session_terminated` 为真，跨键写操作仍可能留下短期锁。按隔离结果处理 |

需要限制自管事务中的某条语句，或给单笔事务设置锁等待上限，见[事务取消与回滚确认](../../crates/plugins/docs/SEAORM.md#带超时的事务取消与回滚确认)。
