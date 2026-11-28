# task-queues

围绕电商订单扣款与后台报表导出场景，演示高优任务防阻塞隔离、同事务可靠投递、队列积压巡检以及零开发成本的死信运维流程。

## 核心看点

- **队列并发隔离与单次提权**：耗时报表走独立 `reports` 队列限流，满载时绝不挤占默认队列的实时扣款；紧急报表可在提交点动态抬升优先级。
- **命名定时计划自动对账**：同一个 `ExportReport` 类型通过 `App::cron_named` 注册日报与月报两份独立计划，启动期自动与共享存储对账同步。
- **业务写库与任务发布同事务**：订单落表、扣款任务入队和领域事件记录共享同一个 SQLite 写事务，回滚时同步撤销，杜绝孤儿扣款。
- **内置死信处理流程**：终态失败记录自动转入 `Dead` 状态，无需编写管理接口即可用 binary 内建的 `task dead` 子命令分页查看、重放或清理。

## 声明

示例定义三个后台任务，声明语法与调度规则见 [死信、优先级与队列](../../docs/guide/04-tasks.md#死信优先级与队列) 与 [TASK 第 8 节](../../capabilities/task/docs/TASK.md#8-死信优先级与队列分组)：

| Task | 声明属性 | 职责与行为 |
| --- | --- | --- |
| `ChargeCard` | `dead_letter`、`priority = "high"`（默认队列） | 执行订单扣款；模拟支付网关下线时返回业务错误，直接进入 `Dead` 死信表 |
| `ExportReport` | `queue = "reports"`、`priority = "low"` | 生成经营报表；受 `reports` 队列并发上限约束，`?urgent=true` 可单次提权为 `High` |
| `WatchReportBacklog` | 默认队列，命名 Cron 每分钟触发 | 巡检 `reports` 队列待领取积压数，超阈值时发布告警事件 |

`ExportReport` 通过 `App::cron_named` 注册 `daily-sales`（每日 `02:00:00`）与 `monthly-ledger`（每月 1 日 `04:00:00`）两份命名计划。默认业务库与 Task 存储共用工作目录下的 `task-queues.sqlite`。

## 下单与业务事务

`POST /orders/{order}` 在 `ctx.db()?.begin_write()` 开启的同一个数据库写事务中插入订单记录、调用 `ctx.submit(ChargeCard { order }).within(&txn)` 排入扣款任务，并调用 `ctx.emit(OrderPlaced { order }).within(&txn)` 写入领域事件。

一旦事务回滚，扣款任务与待发事件同步丢弃；仅当事务提交成功后，worker 才会领取任务且事件订阅者才会触发，详见 [后台任务教程](../../docs/guide/04-tasks.md) 与 [事件教程](../../docs/guide/07-events.md)。

## 积压告警

`App::cron_named("report-backlog", "0 * * * * *", WatchReportBacklog { limit: 100 })` 每分钟调用 `ctx.tasks()?.backlog().await?` 检查积压，当 `ExportReport` 待领取数超过阈值时发布 `ReportBacklogHigh { queued, limit }`。

多进程下命名 Cron 每次仅由单节点触发，结合指标 `kxed_task_ready_items` 与 `kxed_task_queue_wait_seconds` 的观测方式见 [可观测性指南](../../deploy/observability/README.md)。

## 本地运行

将 `reports` 队列并发上限设为 2 并在仓库根目录启动服务（监听 `127.0.0.1:8080`）：

```bash
KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2 cargo run --locked -p kxed-example-task-queues
```

## 验证请求

另开终端将模拟支付网关切为下线，触发一笔扣款制造死信，随后恢复网关：

```bash
curl --fail -X POST http://127.0.0.1:8080/gateway/down
curl --fail -X POST http://127.0.0.1:8080/charges/42; echo
curl --fail -X POST http://127.0.0.1:8080/gateway/up
```

扣款接口返回 `202` 与 `{"task_id":"<TaskId>"}`，查询 `GET /charges/<TaskId>/status` 可观察到状态落入 `{"status":"dead"}`。

## 死信运维

直接使用同一个 binary 的内建命令查询、重放和清理死信（命令进程不抢领任务，重放生成的新任务交由在线服务进程执行，退出码见 [内建命令](../../docs/guide/09-commands.md#内建命令)）：

```bash
cargo run --locked -p kxed-example-task-queues -- task dead list --json
cargo run --locked -p kxed-example-task-queues -- task dead retry <id>
cargo run --locked -p kxed-example-task-queues -- task dead retry --all --name ChargeCard
cargo run --locked -p kxed-example-task-queues -- task dead purge <id> --force
cargo run --locked -p kxed-example-task-queues -- task list
cargo run --locked -p kxed-example-task-queues -- cron list
```

| 运维子命令 | 用途说明 |
| --- | --- |
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>]` | 按进入死信时间升序分页列出失败记录 |
| `task dead retry <id>...` | 保留原输入、幂等键与优先级重新投递并打印新旧 ID 对照 |
| `task dead retry --all [--name <task>] [--after <cursor>]` | 按存储时钟快照批量重放（单批上限 10000 条，未完返回 `next` 游标续接） |
| `task dead purge <id>... --force` | 永久清除指定死信记录（非交互脚本须带 `--force`） |
| `task list`、`cron list` | 查看各任务声明实时积压数与命名 Cron 下次执行时刻 |

若需在自定义管理路由中处理死信，可直接调用 `TaskService` API（见 [在自己的路由里处理死信](../../capabilities/task/README.md#在自己的路由里处理死信)）。运行完整测试套件：

```bash
cargo test --locked -p kxed-example-task-queues
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 默认 SQLite 配置、两份报表命名 Cron、积压巡检 Cron 与 HTTP 路由注册 |
| [src/jobs.rs](src/jobs.rs) | `ChargeCard`（高优带死信）与 `ExportReport`（独立 `reports` 队列）实现 |
| [src/orders.rs](src/orders.rs) | 订单表迁移，以及单事务写表、排入扣款任务与发布领域事件 |
| [src/backlog.rs](src/backlog.rs) | `WatchReportBacklog` 定时读取 `TaskService::backlog()` 并触发超限事件 |
| [src/tests.rs](src/tests.rs) | 验证死信 CLI 重放/清理、队列限流、单次提权及事务原子性的集成测试 |
