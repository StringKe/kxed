# 入口怎么选

## 事务重放：`transaction` 与 `with_tx_retry`

默认用 `AppCtxDatabase::transaction`。手册见 `crates/plugins/docs/SEAORM.md` 「两个重试入口怎么选」。

| 对比 | `ctx.transaction(attempts, work)` | `seaorm::with_tx_retry(db, work)` |
| --- | --- | --- |
| 闭包错误类型 | `AppErr` | `DbErr` |
| 次数与退避 | 次数自己传，退避固定 | 默认 5 次，`TxRetryConfig` 可调 |
| 请求期限 | 退避越过 `ctx.deadline()` 就停 | 不看期限 |
| 重放哪些错误 | 归成 503 `database_busy` 的全部错误 | `seaorm::is_retryable_tx_conflict` 认定的冲突 |
| TiDB 8002（`SELECT FOR UPDATE` 写冲突） | 不重放 | 重放 |

- handler、任务、过程里写业务事务，用 `ctx.transaction`。只有连接池时用 `seaorm::transaction(&db, attempts, work)`。
- 闭包只产生 `DbErr`、手里只有 `DatabaseConnection` 的底层代码，或必须重放 TiDB 8002，用 `seaorm::with_tx_retry` 或 `seaorm::with_tx_retry_with_config`。
- 两个入口不嵌套，也不再套 `for` 循环。
- 整笔事务要限时用 `ctx.transaction_for`，它只执行一次，不重放。
- 版本号冲突是业务结果，两个入口都不重放。要重试就在事务外用 `error::CallRetry`，错误类型实现 `CallFailure` 并把这类冲突归为 `NotExecuted`。

## 重试

| 场景 | 用 |
| --- | --- |
| 数据库事务冲突 | 上一节的事务入口 |
| 单次出站 HTTP | `HttpRequest::retry`，按 `CallFailure` 分类决定能否重发 |
| 任意返回 `CallFailure` 错误的异步调用（`AppErr` 已实现） | `error::CallRetry`：`CallRetry::new(3).backoff(..).run(..)` |
| 要跨进程重启的重试 | `#[task]` 加 `RetryPolicy` |
| 只要退避时长（自己管状态的投递表） | `retry::BackoffPolicy::delay_for_attempt` |

## 锁与租约

| 场景 | 用 | 说明 |
| --- | --- | --- |
| 周期任务只跑一份 | `App::cron` | 不需要锁和租约 |
| 短时互斥，拿不到就放弃 | `Cache::run_exclusive`、`Cache::try_lock` | 没有递增的持有者编号 |
| 任务可能超过租期 | `CacheLock::spawn_renewal` | 丢弃守卫就停止续租 |
| 长时间独占一项工作，用数据库 | `seaorm::WorkerLease` | 不自动续期，按小于 `ttl` 的间隔调 `renew`，写事务里调 `verify_owned` |
| 按行挡住旧持有者的迟到写入 | `fence::FencedTable` | 持有者编号用租约的 `fencing_token` 这类单调递增值 |
| 固定数量的槽位分给多实例，要 Redis | `redis::SlotLeasePool` | `maintain_until_lost` 自动续期，写回时校验 `epoch` |
| 同一账号或订单的任务串行 | `#[task(exclusive = "account:{account_id}")]` | 需要持久任务存储 |

跨 Local、Redis、SQL 三种后端的锁在 `kxed::plugins::cache`，不在 `kxed::plugins::redis`。

## 去重与幂等

| 场景 | 用 |
| --- | --- |
| HTTP 写路由按 `Idempotency-Key` 回放响应 | `cache::IdempotencyLayer` |
| 提交后台任务时去重 | `Submit::key`、`Submit::maybe_key`、`#[task(unique = "order:{id}")]` |
| 短时间内挡住重复点击 | `Cache::insert_if_absent`、`Cache::try_cooldown` |
| 回调按事件只处理一次 | `Cache::once` |
| 资金与库存 | 业务表唯一键，加上面任一层 |

## 限流

| 场景 | 用 |
| --- | --- |
| 过程按调用者限流 | 宏参数 `rate_limit = QUOTA` |
| handler 里按自定义键，或事后退还额度 | `ctx.rate_limiter()?` |
| 限制自己发出去的请求 | `OutboundPacer` |
| 限制任务执行速率 | `#[task(rate = "60/1m")]` |

## 事件与投递

| 场景 | 用 |
| --- | --- |
| 本应用内通知，丢了无妨 | `#[on(E)]` |
| 本应用内，不能丢 | `#[on(E, durable)]`，`ctx.emit(..)` 配 `.within(&txn)` |
| 跨应用的业务事件，带历史和去重 | `domain_events::DomainEventsPlugin` |
| 要对方立刻回结果 | `ctx.mesh().peer("billing").call(..)` |
| 自己的投递表和回写规则 | `outbox` 的 `run_relay_loop`、`BackoffSchedule`、`LeaseOwner` |

## 配置

启动时定下的值用 `ConfigSection`，`config check` 能提前发现错误。运营在线改的值用 `ctx.settings::<T>()`。
