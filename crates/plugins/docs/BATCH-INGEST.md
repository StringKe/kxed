# 批量写入

[官方插件](README.md)

高频日志或埋点先提交给命名管道，再由后台调用 `BatchSink` 写入下游。`enqueue` 成功只说明缓冲区接收了记录。下游在确认前可能收到同一条记录多次，写库时用业务标识去重。

| 需要 | 后端 | 前提与故障范围 |
| --- | --- | --- |
| 低延迟，允许重启时丢掉积压 | `memory`，默认 | 开启 `batch-ingest`。缓冲只在当前进程 |
| 同一台机器重启后续写 | `disk_spool` | 给每条管道提供编解码器和独立持久目录。默认 JSONL，可用 SQLite WAL |
| 进程故障后由其他实例接手 | `redis` | 开启 `batch-ingest-redis` 并注册 [RedisPlugin](REDIS.md)。恢复能力取决于 Redis 的可用性和持久化配置 |

```mermaid
flowchart LR
    req["ctx.batch_ingester::<T>(name)"] --> buf["内存、本地磁盘或 Redis Streams"]
    buf -->|"条数 / 字节 / 定时三触发"| flush["后台刷批引擎（指数退避重试）"]
    flush --> sink["BatchSink::flush(ctx, batch)"]
    flush -->|"Poisoned 毒丸错误"| bisect["二分拆条隔离坏记录"]
    bisect --> dlq["BatchDeadLetterSink（死信落盘 / 告警）"]
```

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["batch-ingest", "batch-ingest-redis"] }
async-trait = "0.1"
```

`batch-ingest` 会为 JSONL 存储启用 `tokio/fs`，应用不用自己打开。

下面注册 `audit` 管道。示例省略业务表定义，`AuditSink::flush` 只展示签名，接入时要在批量写入成功后再返回 `Ok(())`。只用内存或本地 JSONL 可以去掉 `batch-ingest-redis`。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use async_trait::async_trait;
use kxed::plugins::batch_ingest::{
    BatchFlushError, BatchIngestPlugin, BatchPipelineOptions, BatchPipelineSpec, BatchSink,
};
use kxed::prelude::*;
use std::time::Duration;

#[derive(Clone, Serialize, Deserialize, Validate, ToSchema)]
pub struct AuditEvent {
    #[garde(length(min = 1))]
    pub actor: String,
    #[garde(length(min = 1))]
    pub action: String,
}

struct AuditSink;

#[async_trait]
impl BatchSink<AuditEvent> for AuditSink {
    async fn flush(&self, ctx: &AppCtx, batch: Vec<AuditEvent>) -> Result<(), BatchFlushError> {
        // 使用单条批量 INSERT 将 batch 写入数据库或 ClickHouse...
        let _ = (ctx, batch);
        Ok(())
    }

    fn estimate_bytes(&self, item: &AuditEvent) -> usize {
        item.actor.len() + item.action.len() + 32
    }
}

#[mutation(name = "audit.record", post = "/api/audit")]
pub async fn record_audit(ctx: &AppCtx, input: AuditEvent) -> Result<(), AppErr> {
    ctx.batch_ingester::<AuditEvent>("audit")?
        .enqueue(input)
        .await?;
    Ok(())
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let spec = BatchPipelineSpec::new("audit", AuditSink)
        .with_json_codec()
        .with_options(
            BatchPipelineOptions::new()
                .with_max_batch_items(200)
                .with_flush_interval(Duration::from_millis(300)),
        );
    App::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .run()
        .await
}
```

## 指定批次和处理失败记录

### 注册管道与单管道覆写

管道名称须符合 `1..=64` 位 `[a-z0-9_-]` 且以小写字母或数字开头。`BatchIngestPlugin` 提供三种注册入口：

- `with_pipeline(name, sink)`：注册内存攒批管道，记录类型 `T` 无需实现 `Serialize`。
- `with_durable_pipeline(name, sink)`：自带 `JsonRecordCodec<T>`，可直接按配置在 `memory` 与 `redis` 后端间无代码切换。
- `with_pipeline_spec(BatchPipelineSpec)`：完整配置单管道死信接收器 `.with_dead_letter(...)`、自定义编解码器 `.with_codec(...)` 及单管道覆写参数 `BatchPipelineOptions`（未覆写字段继承 `[batch_ingest]` 全局配置）。

记录类型含 `String`、`Vec` 或 `serde_json::Value` 等堆分配字段时，建议在 `BatchSink::estimate_bytes` 中返回接近实际占用的字节估算值，使 `max_batch_bytes` 与 `max_buffered_bytes` 水位精准生效。

### 在本机重启后继续投递

把快速接入中的 `spec` 换成下面的定义。`with_disk_spool` 同时选定后端和运行参数。只在配置文件中设 `batch_ingest.backend = "disk_spool"` 仍缺少目录，省略编解码器或 `DiskSpoolOptions` 会在启动时失败。

<!-- 不编译：复用上文的 AuditSink 和 AuditEvent -->
```rust,ignore
use kxed::plugins::batch_ingest::DiskSpoolOptions;

let spec = BatchPipelineSpec::new("audit", AuditSink)
    .with_json_codec()
    .with_options(
        BatchPipelineOptions::new()
            .with_disk_spool(DiskSpoolOptions::new("./data/audit")),
    );
```

- JSONL 默认合并 5 ms 内的写入，最多 1000 条，文件轮换间隔 60 秒。重启时从同一目录恢复积压，跳过损坏行。段内记录全部结清后，框架自动清理该段，最后一段也一样。正常停机后，框架不再重投已全部确认的最后一段。段内还有未结清记录时，只重投未结清项。进程强杀等异常中断仍按至少一次语义恢复未结清记录。不同进程和管道不要共用一个 JSONL 目录。
- 改用 SQLite WAL 时另开 `seaorm-sqlite` 特性，并对 `DiskSpoolOptions` 调用 `with_mode(DiskSpoolMode::Sqlite)`。文件名为 `<管道名>.sqlite`。
- 积压不超过 10,000 条时用 `Live`，默认每批最多 500 条、1 MiB，间隔 200 ms。超过时切换到 `Backfill`，默认每批最多 2000 条、4 MiB，间隔 20 ms。分别用 `with_live_pace`、`with_backfill_pace` 和 `with_backfill_threshold_items` 调整。
- 现有[磁盘入队实现](../src/batch_ingest/disk_spool/pipeline.rs)会等待写入本地缓冲，未用请求截止时刻、取消信号或内存水位限制这次追加。监控磁盘余量并给目录设置容量预算。解码失败的记录会记日志、跳过并结清，变更编解码器前先处理旧积压。

### 入队、背压与手动冲刷

`ctx.batch_ingester::<T>(name)?` 返回的 `BatchIngester<T>` 带有当前请求的截止时刻和取消信号。内存和 Redis 在等待容量时使用这些限制。

| 方法 | 行为说明 |
| --- | --- |
| `enqueue(item)` / `enqueue_many(iter)` | 异步提交一条或多条。内存和 Redis 满载时，`Reject` 立刻返回 503 `batch_ingest_busy`，`Wait` 等待至请求截止时刻或 `wait_timeout` |
| `enqueue_for(item, dur)` / `enqueue_by(item, deadline)` | 为本次等待附加更严格的超时或绝对截止时刻 |
| `try_enqueue(item)` / `try_enqueue_many(iter)` | 只有内存支持非阻塞入队，磁盘和 Redis 要用异步入口 |
| `flush()` | 唤醒当前管道的后台任务，按下表所列的后端条件等待返回 |
| `snapshot()` / `is_draining()` | 读取当前管道实时水位、累计入队/刷批/死信计数及停机排空状态 |

内存管道单次提交的条数或估算字节数超过 `max_buffered_items` 或 `max_buffered_bytes` 时，直接返回 413 `batch_ingest_too_large`。缩小提交批次后再试。

### 如何判断刷批是否完成

`BatchIngester::flush().await` 返回成功时，各后端等待的条件不同。调用方要确认某条业务记录已写入，仍要按业务标识查询下游。

| 缓冲后端 | `flush()` 何时返回 | 仍需核对 |
| --- | --- | --- |
| [内存](../src/batch_ingest/memory_pipeline/worker.rs) | 记下调用时最后的入队序号，等后台任务处理到该序号；启用 `require_sink` 时会等待该序号及之前的失败死信完成交付，最长等 `drain_timeout`，到期仍有未交付项返回 `UndeliveredDeadlineExceeded`（含未交付数量） | 启用 `require_sink` 时未交付死信留在内存并计入容量，进程退出后不保留；未启用时按原策略记错放行，仍需核对下游结果和死信接收器 |
| [本地磁盘](../src/batch_ingest/disk_spool/pipeline.rs) | 等待本地待处理计数归零，最长等 `drain_timeout`，到期仍有未交付项返回 `UndeliveredDeadlineExceeded`（含未交付数量） | 排空还包括跳过损坏记录或交给死信处理的情况。持续入队也可能拖长等待时间 |
| [Redis Streams](../src/batch_ingest/redis_worker.rs) | 触发一次消费循环，当前进程的待处理批次为空时通知等待者。每轮只读取本批容量以内的记录 | 流里可能还有未读消息。读失败、死信写入失败或 `XACK` 失败时，`flush()` 仍可能返回成功 |

Redis 下应分别核对消费组积压、待确认列表（PEL）、死信存储和下游实际写入结果。检查日志中的 `XREADGROUP`、`XACK` 和死信错误。待确认记录可能在租约空闲超时后被其他实例接管，补发时复用同一业务标识。

### 刷批错误分类、毒丸二分隔离与死信

默认 `flush_with_outcome` 调用 `flush`，成功时返回 `BatchOutcome::AllAccepted`。下游按条返回结果时，实现 `flush_with_outcome` 并按输入顺序返回 `BatchOutcome::Partial`。

| 每条记录的 `BatchItemOutcome` | 下一步 |
| --- | --- |
| `Accepted` | 本条结清，已去重的记录也可返回这个状态 |
| `Retryable { message }` | 只重试尚未成功的记录。回执长度不足时，缺失的尾部也按可重试处理 |
| `Rejected { message }` | 进入死信处理，不重发整批 |

没有逐条回执时，用 `BatchFlushError` 描述整批失败。

| `BatchFlushError` 变体 | 引擎处置策略 |
| --- | --- |
| `Retryable { message, retry_after }` | 暂时性故障（锁等待、连接抖动、503），按 `initial_backoff` 至 `max_backoff` 指数退避重试至 `max_retries`；若指定 `retry_after` 优先尊重该延迟；耗尽后整批送入 `BatchDeadLetterSink`（`DeadLetterKind::RetriesExhausted`） |
| `Poisoned { message }` | 开启 `isolate_poisoned = true`（默认）时自动二分拆批重试，放行所有正常记录，将定位到的坏记录交 `BatchDeadLetterSink`（`DeadLetterKind::Poisoned`） |
| `Fatal { message }` | 永久错误（权限失效、表缺失），立即停止重试并整批交 `BatchDeadLetterSink`（`DeadLetterKind::Fatal`） |

默认 `dead_letter_policy = "log_and_drop"`，没有死信接收器时会记错并丢弃。需要追查或重放时，注册 `BatchDeadLetterSink` 并设 `require_sink`：

- 内存管道启用 `require_sink` 后，死信写入失败的记录会留在内存缓冲区并计入条数/字节容量（容量满时按既有 `reject` / `wait` 背压生效，不静默丢弃），按 `initial_backoff` 至 `max_backoff` 有界退避仅重试死信接收器，不再重调已返回 `Fatal` 的主写入，已交付记录不重送。`flush()` 与停机排空到期仍有未交付项时返回失败并给出未交付数量；**内存管道在进程退出后不保留任何缓冲记录**，不承诺跨崩溃恢复。
- 本地磁盘管道（JSONL 与 SQLite）在进程内区分「待主写入」与「待重试死信」：死信写入失败后按 `initial_backoff` 至 `max_backoff` 有界退避仅重试死信，不再重调主写入；未结清记录留在磁盘上，重启后仍可恢复。

可参考[磁盘恢复、损坏行与部分成功测试](../src/batch_ingest/disk_spool/tests.rs)。

### 优雅停机排空与多实例 Redis Streams

- `begin_drain` 拒绝新入队，返回 503 `batch_ingest_draining`。`drain` 在 `drain_timeout` 和剩余停机时间内等待排空。内存管道超时时记录剩余条数和字节数，中止后台任务并返回 `BatchIngestError::UndeliveredDeadlineExceeded`（`require_sink` 且有未交付项时，携带未交付数量）或 `BatchIngestError::DeadlineExceeded`，未写出的内存记录在进程退出后不会保留。
- 跨节点接管时启用 `batch-ingest-redis` 或 `cluster-backends`，注册 `RedisPlugin`，设置 `batch_ingest.backend = "redis"`，管道必须有编解码器。后端统一支持单机、主备、Sentinel 和 Cluster 四类拓扑。
  - `redis_key_prefix` 与管道名均经 `escape_hash_tag` 转义，Stream 键格式为 `<escaped_prefix>{pipeline:<escaped_pipeline>}`。Lua 脚本先检查 `XLEN + count <= redis_stream_max_len`，再用 `XADD` 批量写入。
  - 超限拒绝整批或按 `BackpressurePolicy::Wait` 等待，不裁剪未消费消息。
  - 消费组通过 `XREADGROUP` 取批，落盘后经单键原子 Lua 脚本完成 `XACK` 与 `XDEL`（按 512 条分片）。停机时已读到但未处理的消息不处理也不主动归还，会留在待处理列表（PEL）里，等 `redis_claim_idle_timeout` 空闲期到期后才被其他实例经 `XAUTOCLAIM` 接手。

## 配置

| 键 | 缺省 | 范围与含义 |
| --- | ---: | --- |
| `batch_ingest.backend` | `memory` | 缓冲后端：`memory`（进程内有界缓冲）、`disk_spool`（本地磁盘 Spool）或 `redis`（Redis Streams 持久化缓冲） |
| `batch_ingest.max_batch_items` | `500` | 单批最大记录条数，范围 `1..=100000` |
| `batch_ingest.max_batch_bytes` | `1048576`（1 MiB） | 单批最大估算字节数，范围 `64..=256 MiB` |
| `batch_ingest.flush_interval` | `500ms` | 定时刷批最大等待间隔，范围 `1ms..=5m` |
| `batch_ingest.max_buffered_items` | `10000` | 管道缓冲区最大记录条数，不小于 `max_batch_items`，上限 `10000000` |
| `batch_ingest.max_buffered_bytes` | `33554432`（32 MiB） | 管道缓冲区最大估算字节数，不小于 `max_batch_bytes`，上限 `2 GiB` |
| `batch_ingest.backpressure` | `reject` | 缓冲满载策略：`reject`（立返 503）或 `wait`（在期限内等待释放） |
| `batch_ingest.wait_timeout` | `5s` | `wait` 策略单次入队默认等待上限，范围 `1ms..=5m` |
| `batch_ingest.max_retries` | `3` | 可重试刷批失败的最大重试次数，范围 `0..=20` |
| `batch_ingest.initial_backoff` | `100ms` | 指数退避初始延迟，上限 `1m` |
| `batch_ingest.max_backoff` | `5s` | 指数退避最大延迟，范围 `initial_backoff..=10m` |
| `batch_ingest.isolate_poisoned` | `true` | 遇 `BatchFlushError::Poisoned` 时是否启用二分拆条隔离坏记录 |
| `batch_ingest.dead_letter_policy` | `log_and_drop` | 无死信接收器时策略：`log_and_drop`（默认，记错确认）或 `require_sink`（强制要求死信接收器且拒绝无死信 `XACK`） |
| `batch_ingest.drain_timeout` | `15s` | 停机排空单管道最大等待时长，范围 `100ms..=10m` |
| `batch_ingest.redis_key_prefix` | `kxed:batch_ingest:` | Redis Stream 键名前缀，1..=128 字节无空白 |
| `batch_ingest.redis_stream_max_len` | `100000` | 单管道 Redis Stream 硬上限最大积压条数（Lua 原子校验 `XLEN + count <= redis_stream_max_len`，超限拒绝整批且不裁剪未消费消息），范围 `1..=10000000` |
| `batch_ingest.redis_consumer_group` | `kxed-batch-ingest` | Redis Streams 消费组名称，1..=64 字节无空白 |
| `batch_ingest.redis_claim_idle_timeout` | `30s` | 崩溃节点或停机未处理消息在待处理列表（PEL）中被 `XAUTOCLAIM` 接管前的空闲阈值，范围 `100ms..=1h` |
| `batch_ingest.redis_poll_interval` | `100ms` | Redis Streams 后台拉取轮询间隔，范围 `10ms..=30s` |

## 错误码与 Prometheus 指标

`BatchIngestError` 经 `batch_ingest_error_of`（或 `?`）映射为带 `CallFailure` 分级的 `AppErr`：

| `BatchIngestError` 变体 | HTTP 状态码 | 错误码 | 说明 |
| --- | ---: | --- | --- |
| `Overloaded` | 503 | `batch_ingest_busy` | 缓冲区已满且策略为 `reject`（`NotExecuted`，可退避重试） |
| `Draining` | 503 | `batch_ingest_draining` | 管道正处于停机排空阶段（`NotExecuted`） |
| `DeadlineExceeded` | 503 | `batch_ingest_timeout` | `wait` 模式下等待缓冲释放超时或取消（`NotExecuted`） |
| `UndeliveredDeadlineExceeded` | 503 | `batch_ingest_timeout` | 刷批或停机排空超时且仍有未交付记录，携带 `undelivered_items` 数量（`Indeterminate`） |
| `BackendUnavailable` | 503 | `batch_ingest_unavailable` | Redis Stream 后端不可达或不支持同步非阻塞入队（`NotExecuted`） |
| `BackendIndeterminate` | 500 | `batch_ingest_indeterminate` | 持久缓冲的提交或回滚结果不明，记录可能已经落盘，不要对非幂等数据自动重发（`Indeterminate`） |
| `Closed` | 503 | `batch_ingest_closed` | 后台刷批协程已退出（`NotExecuted`） |
| `PayloadTooLarge` | 413 | `batch_ingest_too_large` | 单次提交体超过缓冲区最大容量上限（`Settled`） |
| `NotRegistered` / `PipelineNotFound` / `PipelineTypeMismatch` / `Serialization` | 500 | `state_not_registered` / `batch_ingest_not_found` / `batch_ingest_mismatch` / `encode_failed` | 装配缺失、管道名或泛型类型不匹配、编解码失败 |

| 指标 | 类型与标签 | 含义 |
| --- | --- | --- |
| `kxed_batch_ingest_enqueue_total` | Counter（`name`, `outcome`） | 入队请求计数（`accepted` 或各类拒收结局） |
| `kxed_batch_ingest_flush_total` | Counter（`name`, `outcome`） | 刷批执行结局计数（`ok` / 重试 / 死信等） |
| `kxed_batch_ingest_flush_duration_seconds` | Histogram（`name`） | 单次刷批落盘耗时（秒） |
| `kxed_batch_ingest_dead_letter_total` | Counter（`name`） | 进入死信回调的记录总数 |
| `kxed_batch_ingest_buffered_items` | Gauge（`name`） | 当前缓冲区待落盘的记录条数 |
| `kxed_batch_ingest_buffered_bytes` | Gauge（`name`） | 当前缓冲区待落盘的估算字节数 |
