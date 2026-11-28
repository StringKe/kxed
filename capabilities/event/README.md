# Event 能力（`kxed-event`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-event` 提供服务端进程内与跨进程的类型化领域事件扇出能力：应用用 `#[event]` 声明事件载荷，用 `#[on(T)]` 声明订阅函数。在 `kxed` 主包中已默认装配本能力，业务代码直接通过 `use kxed::prelude::*;` 引入并用 `ctx.emit(event).await?` 发布事件。

深入合同见 [EVENT 合同](docs/EVENT.md)、[Event 订阅教程](../../docs/guide/07-events.md) 与 [产品规格第 1.1 节](../../docs/SPEC.md#11-能力边界)。

## 快速上手

业务应用直接使用主包 `kxed = "0.0.1-alpha"` 即可（见[仓库 README 快速开始](../../README.md#快速开始)）。单独依赖底层 crate 时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-event = "0.0.1-alpha"
```

声明事件与订阅函数：

```rust
use kxed_core::AppCtx;
use kxed_event::{event, on};

#[event(name = "audit.recorded")]
#[derive(Debug)]
struct AuditEvent {
    action: String,
}

#[on(AuditEvent)]
async fn record_audit(event: AuditEvent) {
    tracing::info!(action = %event.action, "audit");
}

#[on(AuditEvent)]
async fn count_audit(ctx: &AppCtx, _event: AuditEvent) {
    if let Some(counter) = ctx.state::<std::sync::atomic::AtomicU64>() {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}
```

## 核心入口与三种投递语义

| 入口 | 作用 |
| --- | --- |
| `#[event]`、`Event` | 声明领域事件结构体及跨进程 / WebSocket 识别名 `Event::NAME`（1..=256 可见 ASCII，启动期校验全局唯一） |
| `#[on(E)]`（默认 `Once`） | 仅在调用 `emit` 的当前进程异步执行一次，扩容到多进程不会重复放大副作用 |
| `#[on(E, every_process)]` | 本机与集群内每个存活节点各执行一次，适合刷新进程内本地缓存；内部禁止再次 `submit`、`schedule_cron` 或 `emit`（返 `ForbiddenOrigin`） |
| `#[on(E, durable)]` | 由 `kxed` 主包为每个订阅者写入一条持久 Task（支持 `name`、`aliases` 与 `.within(&txn)` 同事务提交，改名规则见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)），至少执行一次 |
| `EventPlugin`、`EventService`、`EventConfig` | 管理事件注册表、64 分片有界队列、`KIND_EVENT` 跨进程广播与 `event.handler_timeout`（默认 `30s`） |
| `AppCtxEventFanout`（`ctx.emit_fanout`） | 脱离 `kxed` 主包时的底层同步内存扇出入口（跳过 `durable` 订阅并计入 `kxed_event_durable_skip_total{name}`） |

订阅函数签名与编解码规则：

- **函数签名**：支持 `(event)` 或 `(ctx: &AppCtx, event)`（`durable` 首参也支持 `&TaskCtx`），返回 `()` 或 `Result<(), E>`（`durable` 要求 `E: CallFailure`，`Settled` 错误进死信，其余按退避重试）。
- **载荷编码与边界**：跨进程采用按字段名的 CBOR 编码并自动传递 trace 上下文（坏帧计入 `kxed_event_decode_reject_total` / `kxed_event_wire_reject_total`）；向浏览器客户端推送消息请使用基于 `kxed-presence` 的 `ctx.push` 与 `ctx.broadcast`。

## 容量与独立组装

进程内内存扇出采用固定有界配额（64 个分片、每订阅者 256 条与 1 MiB、全进程在途 64 MiB）：

- **满载即丢弃**：任一配额触顶时丢弃本次本地投递而不阻塞发布方，递增 `kxed_event_drop_total{name}` 与 `kxed_event_admission_reject_total{scope}`；单帧载荷超出 `kxed_fabric::MAX_PAYLOAD - 8 - name.len()` 返回 `Reject::TooLarge`。
- **超时隔离**：普通与 `every_process` 订阅者按序串行消费，超过 `event.handler_timeout` 即中止当前协程、释放配额并递增 `kxed_event_handler_timeout_total{name}`（另导出 `in_flight`、`total` 与 `seconds_total` 指标）。

脱离 `kxed` 主包使用 `PluginManager` 独立组装时，须先注入 `FabricHandle`，并在插件停机后关闭 Fabric：

```rust
use kxed_core::plugin::PluginManager;
use kxed_event::{EventPlugin, EventService};
use kxed_fabric::FabricHandle;
use std::time::{Duration, Instant};

async fn assemble(fabric: FabricHandle) -> Result<(), Box<dyn std::error::Error>> {
    let mut plugins = PluginManager::new();
    plugins.provide(fabric.clone())?;
    plugins.register(EventPlugin::default())?;
    plugins.boot().await?;

    let _service = plugins.app_state().require::<EventService>()?;
    plugins.shutdown().await?;
    fabric.shutdown_by(Instant::now() + Duration::from_secs(3)).await;
    Ok(())
}
```

## 本地验证

```bash
cargo test --locked -p kxed-event
cargo doc --locked -p kxed-event --no-deps
```
