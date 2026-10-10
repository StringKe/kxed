# Task queues

这个应用演示 Task 的优先级、队列隔离与死信运维。声明与配置语义见 [教程「死信、优先级与队列」](../../docs/guide/04-tasks.md#死信优先级与队列)，`TaskService` 的死信 API 见 [SPEC 第 7.11 节](../../docs/SPEC.md#711-死信优先级与队列分组)。

## 声明

| Task | 声明 | 作用 |
|---|---|---|
| `ChargeCard` | `dead_letter`、`priority = "high"`，默认队列 | 扣款。模拟网关下线时返回业务错误，不重试，直接进入 `Dead` |
| `ExportReport` | `queue = "reports"`、`priority = "low"` | 报表导出。`reports` 队列有自己的并发名额，名额用尽不影响扣款 |

声明里写了 `queue = "reports"`，这个队列就自动存在，不用配置；并发缺省取 `tasks.queues.default_concurrency`，没设时与进程的 Task 并发相同。要给它单独限额，在配置文件 `tasks` 段写 `[queues.reports] concurrency = 2`，或设 `KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2`。`POST /reports/{name}?urgent=true` 用 `ctx.submit(task).priority(TaskPriority::High)` 只抬升这一次提交，声明上的 `low` 不变。

`ExportReport` 另有两份定时计划，用 `App::cron_named(name, "0 0 2 * * *", task)` 按名字登记：`daily-sales` 每天 02:00:00、`monthly-ledger` 每月 1 日 04:00:00（这里用带秒的 6 段写法）。同一 Task 类型的多份计划只能靠名字区分；计划按名字对账，改表达式或 payload 时替换同名计划，删掉其中一行后下次启动取消它。`ctx.cron_schedules::<ExportReport>(None, 16)` 列出两条，`name` 字段是登记的名字。

死信需要持久存储，默认的 `tasks.storage.url` 是工作目录里的 SQLite 文件；多进程共享时按 [CONFIGURATION](../../docs/CONFIGURATION.md) 换成共享数据源。

## 运行

运维路由要求 bearer token。token 是应用自己的 `task_queues.admin_token` 配置段（`src/config.rs`，`#[derive(ConfigSection)]`），与框架配置一样可以写在配置目录下的 `[task_queues]` 段、`.env` 或 `KXED__TASK_QUEUES__ADMIN_TOKEN`。服务进程经 `App::provide_with` 用它构造 `AdminToken`，未设置或不足 16 字节时进程拒绝启动，`KXED_CONFIG_CHECK=1` [预检](../../docs/CONFIGURATION.md#配置预检)执行同一个闭包，报错不回显取值：

```bash
export KXED__TASK_QUEUES__ADMIN_TOKEN=$(openssl rand -hex 16)
KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=2 cargo run --locked -p kxed-example-task-queues
```

制造一条死信，查看后在网关恢复时重放：

```bash
curl --fail -X POST http://127.0.0.1:8080/gateway/down
curl --fail -X POST http://127.0.0.1:8080/charges/42
curl --fail -H "Authorization: Bearer $KXED__TASK_QUEUES__ADMIN_TOKEN" http://127.0.0.1:8080/admin/tasks/dead
curl --fail -X POST http://127.0.0.1:8080/gateway/up
curl --fail -X POST -H "Authorization: Bearer $KXED__TASK_QUEUES__ADMIN_TOKEN" http://127.0.0.1:8080/admin/tasks/dead/<id>/requeue
```

也可以不经 HTTP，用同一个 binary 的管理命令一次重放全部扣款死信：

```bash
cargo run --locked -p kxed-example-task-queues -- replay-dead-letters
```

命令经 `App::run_command` 在同一份配置和 Task 存储上启动，不领取 Task、不排程 Cron，经 `TaskService::requeue_dead_letters` 逐页重放 `ChargeCard` 的死信（第一页由存储时钟定下这一轮，重放后再次失败的记录不算进来，解不开的条目打印原因后跳过），打印 `replayed <n> dead letters` 后停机；新 Task 由服务进程执行。不需要运维 token，因为它只在能读到部署配置的环境里运行；配置里设了 token 时同样校验长度。

## 运维路由

| 路由 | 参数 | 返回 |
|---|---|---|
| `GET /admin/tasks/backlog` | 无 | `{"backlog":[{"name","unfinished","scheduled","queued","running","mapping","waiting_children","reducing"}]}`，来自 `TaskService::backlog()`：共享存储里每个声明未结束的条数，`unfinished` 是六个状态之和，全部进程读到同一结果；死信是终态，不计入。每次请求是一次聚合查询，告警采样按分钟级间隔调用 |
| `GET /admin/tasks/dead` | `name` 按声明名字过滤；`limit` 取 1..=256，缺省 64；`after` 取上一页的 `next` | `{"letters":[{"id","name","dead_at_ms","failure":{"code","message"} 或 null}],"next": 游标字符串或 null}` |
| `POST /admin/tasks/dead/requeue` | 与列表相同的 `name`、`limit`、`after` | `{"requeued":[{"id","task_id"}],"failed":[{"id","code","message"}],"next": 游标字符串或 null}`。每次请求重放一页、耗时有上界；`next` 不为 null 时带上它再请求，直到这一轮处理完。第一页由存储时钟定下这一轮，重放后再次失败的记录留到下一轮 |
| `POST /admin/tasks/dead/{id}/requeue` | 死信的 TaskId | `{"task_id": 新 id}`。用同一声明、输入、幂等键与优先级接纳新 Task，旧 id 之后查询返回 404 |
| `POST /admin/tasks/dead/purge` | JSON `{"ids": [...]}`，至多 256 个 | `{"purged": 条数}`。死信立即过期，由终态回收删除 |

handler 直接用 `Path<TaskId>`、`Json` 里的 `Vec<TaskId>` 与 `Query` 里的 `DeadLetterCursor` 取参数，响应里的 id 与游标都是可以原样带回的字符串。缺少或不匹配 token 返回 401，路径里的 id 格式错误返回 400 `invalid_path`，`after` 格式错误返回 400 `invalid_query`，请求体里的 id 格式错误返回 400 `invalid_json`，`limit` 或 id 数越界返回 400 `task_invalid_page`，不存在或已不是死信的 id 返回 404，存储错误按 [教程的 Task 错误表](../../docs/guide/04-tasks.md#提交与读取结果的错误) 映射。重放与清理会改写 Task 记录，路由与业务路由共用公网端口，所以必须带 token；对外暴露时再叠加 `SecurityPlugin` 与 `AuthorizationPlugin`。

## 验证

```bash
cargo test --locked -p kxed-example-task-queues
cargo xtask code-shape
```

测试在内存 SQLite 上启动整个应用，经 HTTP 让扣款进入死信，验证未设置、空串与过短的 token 让 `check_config` 失败且报错不回显 token、`.env` 里的 `KXED__TASK_QUEUES__ADMIN_TOKEN` 被读入、token 校验、分页参数校验、按声明名字过滤、重放后旧 id 读作不存在且新 Task 成功、按页重放带着 `next` 走完一轮、清理后列表为空，以及 `reports` 队列里的报表在单次提升优先级后完成。另有两个用例：两份报表计划按名字各列出一条；服务进程停机后用 `replay-dead-letters` 命令在同一个 SQLite 文件上重放死信，服务进程重启后新 Task 成功、死信列表为空。
