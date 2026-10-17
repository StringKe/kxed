# kxed-event

`kxed-event` 提供 typed、bounded、best-effort 的 server-side Event capability。应用用 `#[event]` 声明事件类型，用 `#[on(T)]` 声明订阅者，用 `EventPlugin` 组装能力。它可以在提供 `FabricHandle` 后直接注册到 `PluginManager`（见下文独立组装），`kxed` facade 的默认 assembly 也安装同一个 `EventPlugin`。

typed 指发布与订阅在编译期绑定同一个 Rust 类型；bounded 指每一级都有容量上限，满了就丢弃对应投递；best-effort 指只尝试接纳，不重试、不落盘，不保证所有订阅者收到通知。subscriber queue 满时只丢弃并计数，`emit` 的 `Ok` 不证明本机或远端送达。需要不丢的语义要自己在业务侧做持久化，Event 不是消息队列；Event 历史与离线补收不做，取舍见 [SPEC 第 1.1 节](../../docs/SPEC.md#11-能力边界)。

```toml
kxed-event = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。

## 独立组装

`EventPlugin` 在 start 阶段从 `AppState` 读取 `FabricHandle`，composition root 必须先 `provide` 它，否则 boot 在 start 阶段失败。Fabric 由 composition root 创建，并在 `PluginManager::shutdown` 之后由它最终关闭：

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

## 声明与订阅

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
# fn main() {}
```

本 crate 的发布从 `AppCtx` 发起：同步的 `ctx.emit_fanout(event)`（`AppCtxEventFanout`），返回 `Result<(), Reject>`，供不经 facade 的 host 使用；应用经 `kxed::prelude` 写的是 facade 的 `ctx.emit(event).await`，它同时投递 durable 订阅者；facade 不导出 `EventService`，要用它的 host 直接依赖本 crate。`AppState` 里没有 `EventService`、启动屏障之前或 drain 之后返回 `Reject::Closed`。跨进程接收走 `EventService::accept`，对应 Fabric 的 `KIND_EVENT`。

`#[on(T)]` 只在 emit 所在进程执行一次，跨进程帧不投递给它，N=1 与 N>1 的副作用次数相同。某个事件只有这类 handler 时，emit 不发跨进程帧。它与 Event 的其余部分一样是 at-most-once：emit 所在进程在派发前崩溃或订阅者队列已满，这次副作用就丢失；必须执行的业务用 `durable`。facade 的 `ctx.emit(event).within(&txn)` 改由提交后执行的投递 Task 派发，崩溃时会重派，这条路径上它与 `every_process` 订阅者是至少一次。`#[on(T, every_process)]` 在每个进程各执行一次：emit 所在进程本机派发，其余进程经 `KIND_EVENT` 收到后再派发，N 个进程就有 N 次副作用，适合清本机缓存这类每个进程都要做的事。生成的 `EventOn` 用 `delivery: OnDelivery::{Once, EveryProcess, Durable}` 区分三者。

`#[on(T, durable)]` 不进进程内队列：facade 的 `ctx.emit(event)` 为每个 durable 订阅者接纳一条持久 Task，再经 `EventService::emit_beside_durable` 把同一份 payload 投给其余订阅者；带 `.within(&txn)` 时这一步改由事务提交后执行的投递 Task 调用。durable 订阅者执行时按订阅者的持久名字经 `durable_handler` 找回订阅者。持久名字是 `#[on(T, durable, name = "..")]` 显式写出的名字，缺省是函数名；宏另登记的 `DurableOnName` 让改名后旧记录经 `aliases` 找回，补 `name` 前按函数名写下的记录也能找回，重名规则见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)。本 crate 的同步 `AppCtxEventFanout::emit_fanout` 与 `EventService::emit` 不执行 durable 订阅者，遇到有 durable 订阅者的 Event 时只执行其余订阅者，计 `kxed_event_durable_skip_total{name}` 并按 Event 限频 warn；经 facade 发布不会出现这种跳过。跨进程帧携带 emit 方的 trace 上下文，handler 在以它为父节点的 `event.handle` span 里执行。

`#[on]` handler 的签名是 `(event)` 或 `(ctx: &AppCtx, event)`，返回 `()` 或 `Result<(), E>`，`Err` 记为一次失败的投递；`#[on(T, durable)]` 的 `E` 必须实现 `CallFailure`，按 `class()` 决定：`Settled` 直接进死信，其余按退避重试。`AppCtx` 来自 `EventPlugin` 所在的 `AppState`，handler 用它读取 typed state 与配置，也可以直接调用 `broadcast`、`resident` 等跨能力方法，不需要进程级 static。`every_process` 订阅在 N 个进程各执行一次，里面的 `submit` 与 `schedule_cron` 返回 `ForbiddenOrigin`；缺省订阅与 `durable` 订阅只执行一次，可以提交 Task；`every_process` 订阅里 `emit` 触发的缺省订阅沿用发布方来源，同样返回 `ForbiddenOrigin`。facade 的 `ctx.emit` 在 `every_process` 订阅里一律返回 `ForbiddenOrigin`，与事件有没有 durable 订阅者无关。

`Event` trait 只有一个常量 `NAME`：它既是跨进程识别用的名字，也是 WebSocket 信封里的 `kind`，缺省是类型名，`#[event(name = "..")]` 改写，要求 1..=256 个可见 ASCII 字符。`EventCodecRegistration` 登记 name、声明位置、codec 与 JSON 函数。`EventPlugin::new()` 不带参数，build 时检查整个二进制里全部 `#[event]` 与 `#[on]` 登记：两个 module 里同名的 `#[event]` 类型启动失败，错误给出两处声明位置，改法是给其中一个写 `#[event(name = "..")]`。

payload 用 CBOR 编码，结构体按字段名编解码，兼容性只按 serde 规则判断：加字段写 `#[serde(default)]`，删字段直接兼容，改字段类型或加枚举变体在解码时明确失败。解码要求恰好用尽输入（`payload_from`），尾随字节按解码失败处理。解不开的 payload 计入 `kxed_event_decode_reject_total`，不错位执行。

## 容量

固定容量由 [fanout 模块](src/fanout/mod.rs) 与 [订阅者通道](src/fanout/subscriber.rs) 定义：64 个 shard，每个订阅者队列 256 条，单订阅者在途字节 1 MiB，进程级在途字节 64 MiB。

上限触发时那一份投递被丢弃并计入 `kxed_event_drop_total{name}`，同时按原因计入 `kxed_event_admission_reject_total{scope}`：`subscriber_items` 是订阅者队列条数满，`subscriber_bytes` 是单订阅者在途字节满，`process_bytes` 是进程在途字节满、这次 emit 在 fan-out 前整体被拒（按该 Event 的订阅者数计）。发布方不阻塞。本机有订阅者却全部拒收、也没有对端接纳时 emit 返回 `Busy`，部分拒收只计 metrics，这是 best-effort 的具体含义。

`#[on]` handler 没有执行时限，框架不取消运行中的 handler，只有进程 drain 的收尾时间到期时才丢弃在途调用。同一 subscriber 的投递串行执行，一次卡住的调用会让它的队列涨满，后续投递按容量丢弃。耗时长或要等外部资源的工作应交给 Task，或在 handler 内自行加 `tokio::time::timeout`。`kxed_event_handler_in_flight{name}` 报告正在执行的调用数，`kxed_event_handler_total{name}` 与 `kxed_event_handler_seconds_total{name}` 累计已结束的调用数与执行秒数（含 decode reject、panic 与 drain 放弃的调用）；在途数持续不归零而完成数不再增长，说明该 Event 的 handler 卡住了。

`emit` 的返回值反映的是准入与跨进程投递，不是本机送达：`Reject::Closed` 表示 service 未开放或 Fabric 不接收，`Reject::TooLarge` 表示编码输出超过预算，`Reject::NoRoute` 表示 Event 名字无效，`Reject::Encode` 表示值无法编码，其余情况透传 `fabric.tell` 的结果。例外是本机至少一个 subscriber 已接纳时，跨进程投递无论 `Busy`、对端断连还是其他拒绝都返回 `Ok`，与 Fabric topic 部分失败同一规则，避免调用方重发让本机 handler 重复执行；本机没有接纳且没有对端接纳时返回各对端失败按优先级聚合的原因，有对端 `Busy` 时为 `Busy`，全部对端断连时为 `PeerDead`。没有对端（N=1 或对端都不接纳 Event）而本机订阅者全部拒收时返回 `Busy`；事件只有缺省订阅者且全部拒收时同样返回 `Busy`。没有任何订阅者时返回 `Ok`。body 预算是 `kxed_fabric::MAX_PAYLOAD - 8 - name.len()`，为跨进程信封保留空间。业务 serializer 返回错误时使用 `Encode` 并写一条带 Event name 的 warn，不会把无法编码的值误报成尺寸超限或路由缺失。`Ok` 不代表任何订阅者真的处理了这条事件。

跨进程 accept 侧无法解开信封或信封 name 与 topic 不一致的坏帧计入 `kxed_event_wire_reject_total`，subscriber 解不开的 payload 计入 `kxed_event_decode_reject_total`，两类都按 Event 与拒绝类别每 30 秒至多写一条带 `suppressed` 的 warn（不含 payload）：Event 是 fire-and-forget，发送方没有应答通道能承接拒绝。同一 `EventRoute` 记录里 `every_process` 订阅者在前、缺省订阅者在后，`accept` 只投递前一段。

## 边界

connection push 与 topic broadcast 不由本 crate 接管，由上层 assembly 在 Presence 的 uid route 之上实现。本 crate 只做进程内 fanout 与跨进程 `KIND_EVENT` 的收发。

API 文档在本地用 `cargo doc --locked -p kxed-event --open` 生成。
