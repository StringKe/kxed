# 重试失败的扣款任务

关闭模拟支付网关，让一笔扣款进入死信。恢复网关后，只重试这笔订单。

## 启动

在仓库根目录运行，把 `reports` 队列并发上限设为 2。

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

提交返回 202。等待上面的查询返回 `{"status":"dead"}`，如果仍在排队，重复最后一条命令。

## 死信运维

恢复网关，确认列表里有这笔失败记录，再按任务 ID 重试。

```bash
curl --fail -X POST http://127.0.0.1:8080/gateway/up
cargo run --locked -p kxed-example-task-queues -- task dead list --json
cargo run --locked -p kxed-example-task-queues -- task dead retry "$id"
cargo run --locked -p kxed-example-task-queues -- task list
cargo run --locked -p kxed-example-task-queues -- cron list
```

重放应返回新任务 ID。用新 ID 查询，成功后原记录应从死信列表移除。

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

`POST /orders/{order}` 在同一事务写订单、提交 `ChargeCard` 并发布 `OrderPlaced`。事务回滚时任务和事件一并撤销。

## 积压告警

`report-backlog` 每分钟检查报表队列。`ExportReport` 等待数量超过 100 时发布 `ReportBacklogHigh`。参见[监控指标](../../deploy/observability/README.md)。

## 源码

[src/main.rs](src/main.rs) · [src/jobs.rs](src/jobs.rs) · [src/orders.rs](src/orders.rs) · [src/backlog.rs](src/backlog.rs) · [src/tests.rs](src/tests.rs)
