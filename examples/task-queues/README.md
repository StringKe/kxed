# 重试失败的扣款任务

关闭模拟支付网关，让一笔扣款进入死信。恢复网关后，只重试这笔订单。

写法见[任务队列教程](../../docs/guide/10-tasks.md)和[定时任务教程](../../docs/guide/11-cron.md)，规则见 [Task 手册](../../crates/runtime/docs/TASK.md)。

## 启动

在仓库根目录运行，把 `reports` 队列并发上限设为 2。命令行进程和 HTTP 服务都从当前工作目录读取 `task-queues.sqlite`。两个终端应使用相同的目录和数据库设置。

```bash
KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2 cargo run --locked -p kxed-example-task-queues
```

## 验证

另开终端关闭网关并创建任务。以下命令需要 jq。

```bash
curl --fail -X POST http://127.0.0.1:8080/gateway/down
id="$(curl -fsS -X POST http://127.0.0.1:8080/charges/42 | jq -er .task_id)"
curl --fail "http://127.0.0.1:8080/charges/$id/status"
```

提交返回 202。等待上面的查询返回 `{"status":"dead"}`，如果仍在排队，重复最后一条命令。`/charges/42` 中的 42 是订单号，查询状态和重试时使用返回的任务 ID。不要为轮询重复提交扣款。

## 死信运维

恢复网关，确认列表里有这笔失败记录，再按任务 ID 重试。

```bash
curl --fail -X POST http://127.0.0.1:8080/gateway/up
cargo run --locked -p kxed-example-task-queues -- --json task dead list
```

确认失败原因后只重放这一条。重放成功会把旧死信移出列表，用新任务 ID 入队。此时扣款可能还没执行，继续查新任务状态。

```bash
replay="$(cargo run --quiet --locked -p kxed-example-task-queues -- --json task dead retry "$id")"
new_id="$(printf %s "$replay" | jq -er '.items[0].new_id')"
curl --fail "http://127.0.0.1:8080/charges/$new_id/status"
cargo run --locked -p kxed-example-task-queues -- --json task dead list
cargo run --locked -p kxed-example-task-queues -- task list
cargo run --locked -p kxed-example-task-queues -- cron list
```

新任务应进入 `succeeded`。若重放命令失败，先核对输出中的 `old_id`、`new_id` 和 `error`，重新列出死信，再决定是否需要重试。

```bash
cargo test --locked -p kxed-example-task-queues
```

## 声明

| Task | 声明属性 | 职责与行为 |
| --- | --- | --- |
| `ChargeCard` | `dead_letter`、`priority = "high"`（默认队列） | 执行订单扣款。模拟支付网关下线时返回业务错误，直接进入 `Dead` 死信表 |
| `ExportReport` | `queue = "reports"`、`priority = "low"` | 生成经营报表。受 `reports` 队列并发上限约束，`?urgent=true` 可单次提权为 `High` |
| `WatchReportBacklog` | 默认队列，命名 Cron 每分钟触发 | 巡检 `reports` 队列待领取积压数，超阈值时发布告警事件 |

`ExportReport` 通过 `App::cron_named` 注册 `daily-sales`（每日 `02:00:00`）与 `monthly-ledger`（每月 1 日 `04:00:00`）两份命名计划。默认业务库与 Task 存储共用工作目录下的 `task-queues.sqlite`。

## 下单与业务事务

`POST /orders/{order}` 在同一事务写订单、提交 `ChargeCard` 并发布 `OrderPlaced`。这依赖于任务与业务数据共用一个数据库。示例让 Task 沿用 `database.url`，不单独配置 `tasks.storage.url`。事务回滚时任务和事件一并撤销。

```bash
curl --fail -i -X POST http://127.0.0.1:8080/orders/43
curl --fail -i -X POST 'http://127.0.0.1:8080/reports/monthly?urgent=true'
```

下单成功返回 201 和扣款任务 ID。订单号是主键，重新演练请换一个未使用的编号。报表接口返回 202，名称限 1 到 64 字节。报表任务只模拟耗时并返回文件名。

## 积压告警

`report-backlog` 每分钟检查报表队列。`ExportReport` 等待数量超过 100 时发布 `ReportBacklogHigh`。示例没有注册接收告警的订阅者。接入值班通知时需自行订阅该事件。参见[监控指标](../../deploy/observability/README.md)。

## 源码

[src/main.rs](src/main.rs) · [src/jobs.rs](src/jobs.rs) · [src/orders.rs](src/orders.rs) · [src/backlog.rs](src/backlog.rs) · [src/tests.rs](src/tests.rs)
