# Task queues

这个应用演示 Task 的优先级、队列隔离、死信运维，以及在业务事务里提交 Task 与发布事件。声明与配置语义见 [教程「死信、优先级与队列」](../../docs/guide/04-tasks.md#死信优先级与队列)，`TaskService` 的死信 API 见 [SPEC 第 7.11 节](../../docs/SPEC.md#711-死信优先级与队列分组)。

## 声明

| Task | 声明 | 作用 |
|---|---|---|
| `ChargeCard` | `dead_letter`、`priority = "high"`，默认队列 | 扣款。模拟网关下线时返回业务错误，不重试，直接进入 `Dead` |
| `ExportReport` | `queue = "reports"`、`priority = "low"` | 报表导出。`reports` 队列有自己的并发名额，名额用尽不影响扣款 |
| `WatchReportBacklog` | 默认队列，按命名 Cron 每分钟执行 | 积压检查。`reports` 队列等待领取的报表超过阈值时发布 `ReportBacklogHigh`，见下文「积压告警」 |

声明里写了 `queue = "reports"`，这个队列就自动存在，不用配置；并发缺省取 `tasks.queues.default_concurrency`，没设时与进程的 Task 并发相同。要给它单独限额，在配置文件 `tasks` 段写 `[queues.reports] concurrency = 2`，或设 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2`。`POST /reports/{name}?urgent=true` 用 `ctx.submit(task).priority(TaskPriority::High)` 只抬升这一次提交，声明上的 `low` 不变。

`ExportReport` 另有两份定时计划，用 `App::cron_named(name, "0 0 2 * * *", task)` 按名字登记：`daily-sales` 每天 02:00:00、`monthly-ledger` 每月 1 日 04:00:00（这里用带秒的 6 段写法）。同一 Task 类型的多份计划只能靠名字区分；计划按名字对账，改表达式或 payload 时替换同名计划，删掉其中一行后下次启动取消它。

业务库缺省是工作目录里的 `task-queues.sqlite`（`main` 用 `with_default` 写入 `database.url`，配置文件或 `KXED__DATABASE__URL` 可以覆盖）。没写 `tasks.storage.url`，所以 Task 存储与死信沿用这个业务库。示例只打开 `seaorm-sqlite`；多进程共享时在 `Cargo.toml` 换成 `seaorm-postgres` 或 `seaorm-mysql`，再把 `database.url` 换成对应的共享库，订单实体与迁移按库方言生成，代码不用改，见 [关系数据库](../../docs/guide/16-database.md) 与 [CONFIGURATION](../../docs/CONFIGURATION.md)。

## 下单与业务事务

`POST /orders/{order}` 在 `ctx.db()?.begin_write()` 开的事务里用订单实体的 `ActiveModel` 写一行，再用 `ctx.submit(ChargeCard { order }).within(&txn)` 提交扣款、`ctx.emit(OrderPlaced { order }).within(&txn)` 发布事件，最后提交事务；写法在 [src/orders.rs](src/orders.rs)。事务回滚时扣款 Task 与事件都不存在，提交后扣款才被领取执行，`OrderPlaced` 的订阅者也在提交后才执行。`orders` 表由启动迁移按实体建出。`.within` 的规则见 [教程「事件」](../../docs/guide/07-events.md) 与 [教程「后台任务」](../../docs/guide/04-tasks.md)。

## 积压告警

`App::cron_named("report-backlog", "0 * * * * *", WatchReportBacklog { limit: 100 })` 每分钟执行一次积压检查，写法在 [src/backlog.rs](src/backlog.rs)。handler 用 `ctx.tasks()?.backlog().await?` 读共享存储里每个声明未结束的记录数，取 `ExportReport` 一行的 `queued`（已到期、等待领取），超过输入里的 `limit` 就 `ctx.emit(ReportBacklogHigh { queued, limit })`。阈值写在计划的输入里，改阈值就是改这一行计划，下次启动按名字替换；通知值班、扩容或暂停上游提交由 `ReportBacklogHigh` 的订阅者决定，本示例只发布不订阅。

多进程部署时 `backlog()` 读的是共享存储，每个进程得到同一结论；命名 Cron 每个 occurrence 只在一个进程上执行，事件每分钟至多一条。框架指标只描述本进程：`kxed_task_ready_items` 是本进程已领取、等执行名额的任务数，`kxed_task_queue_wait_seconds{queue,name}` 是每次 attempt 从可以执行到开始执行的等待，持久任务由别的进程领取时也按存储记下的时刻计算。按队列看等待用 Prometheus 规则 `KxedTaskQueueWaitHigh`，按声明设积压阈值用这里的写法，两者见 [observability](../../deploy/observability/README.md)。

测试先用 `TaskService::pause_queue("reports")` 暂停报表队列，提交两份报表后它们留在存储里；再提交一次 `limit = 1` 的检查，断言发布了一条 `queued = 2` 的 `ReportBacklogHigh`。

## 运行

```bash
KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2 cargo run --locked -p kxed-example-task-queues
```

进程监听 `127.0.0.1:8080`，业务库与 Task 存储都在工作目录的 `task-queues.sqlite`，不需要外部服务。

制造一条死信：先让模拟网关下线，再提交一笔扣款，最后恢复网关：

```bash
curl --fail -X POST http://127.0.0.1:8080/gateway/down
curl --fail -X POST http://127.0.0.1:8080/charges/42
curl --fail -X POST http://127.0.0.1:8080/gateway/up
```

`/gateway/*` 以 204 结束、没有响应体；扣款返回 202 与新 Task 的 id，`ChargeCard` 随即以业务错误失败并进入 `Dead`：

```text
{"task_id":"<TaskId>"}
```

`GET /charges/<TaskId>/status` 读这笔扣款的状态，进入死信后是 `{"status":"dead"}`。

## 死信运维

死信用同一个 binary 自带的命令处理，不需要应用写运维路由。命令读与服务进程相同的配置和 Task 存储，不领取 Task、不排程 Cron，执行完即停机；重放出的新 Task 由服务进程执行。另开一个终端：

```bash
cargo run --locked -p kxed-example-task-queues -- task dead list
cargo run --locked -p kxed-example-task-queues -- task dead retry <id>
cargo run --locked -p kxed-example-task-queues -- task dead retry --all --name ChargeCard
cargo run --locked -p kxed-example-task-queues -- task dead purge <id> --force
cargo run --locked -p kxed-example-task-queues -- task list
cargo run --locked -p kxed-example-task-queues -- cron list
```

服务进程刚启动、还没有死信时，`task dead list` 输出 `No dead letters.`。制造一条死信之后，`task dead list --json` 列出它，`message` 带上 `payment gateway declined order 42`：

```text
{"items":[{"id":"<TaskId>","name":"ChargeCard","failed_at_ms":<ms>,"code":<code>,"message":"<message>"}],"next":null}
```

`task dead retry <TaskId>` 在网关恢复后重放这一条，输出旧 id 与新 id，`--json` 里另有重投成功的行数 `retried`；重放出的 Task 由服务进程执行并成功。

| 命令 | 作用 |
|---|---|
| `task dead list [--name <task>] [--limit <n>] [--after <cursor>] [--all]` | 按死信时刻升序分页，没翻完时末行给出 `next: <cursor>` |
| `task dead retry <id>...` | 用同一声明、输入、幂等键与优先级接纳新 Task，输出新旧 id；旧 id 之后读作不存在 |
| `task dead retry --all [--name <task>] [--after <cursor>]` | 逐页重放，一次至多 10000 条，没处理完时带 `next`，用 `--all --after <next>` 续接；第一页由存储时钟定下这一轮，重放后再次失败的记录留到下一轮 |
| `task dead purge <id>... --force` | 清理死信；非终端下必须带 `--force` |
| `task list`、`cron list` | 每个声明的积压，以及两份报表计划、积压检查计划与下次触发时间 |

加 `--json` 时结果是一份 JSON 文档，分页结果是 `{"items": [...], "next": ...}`，时间字段写成 `*_ms`。`next` 在 `task dead list` 里是下一页的起点，在 `task dead retry --all` 里是这一次没处理到的起点：它不为空时命令仍以 0 退出，脚本要判断 `next` 并带 `--after` 再跑，直到它为空。命令清单见 [运维命令教程的命令表](../../docs/guide/09-commands.md#内建命令)，退出码与命令进程的结局见同一篇。需要远程 HTTP 运维接口时，可以在应用里自己写路由调用 `TaskService` 的死信 API，写法见 [kxed-task 的在自己的路由里处理死信](../../capabilities/task/README.md#在自己的路由里处理死信)。

## 测试

```bash
cargo test --locked -p kxed-example-task-queues
```

测试让服务进程在一个 SQLite 文件上产生三条扣款死信后停机，再用 `App::call` 执行与命令行相同的分发：`task dead list --json` 列出这三条且按名字过滤生效，非法 id 退出 64，`task dead retry <id>` 返回新 id，`purge` 不带 `--force` 时退出 64、带上后清理一条，`retry --all --name ChargeCard` 重放剩下的一条，列表随后为空；服务进程重启后两条新 Task 成功，旧 id 读作不存在。另有三个用例：`cron list` 列出两份按名字登记的报表计划及其下次触发时间；`reports` 队列里的报表在单次提升优先级后完成；`POST /orders/42` 返回的扣款 Task 在提交后成功，`OrderPlaced` 随后发布，`TestApp` 记录里各有一条。测试的业务库与 Task 存储是同一个临时 SQLite 文件。
