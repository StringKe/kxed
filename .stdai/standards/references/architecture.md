---
type: references
name: architecture
description: kxed 分层、Fabric 位置、plugin lifecycle、进程能力开关、协议表面与 Task 语义
applyTo:
  - "crates/**"
  - "capabilities/**"
  - "plugins/**"
  - "examples/**"
---

## Fabric 位于 plugin 之下

顺序固定为 `Fabric boot -> Plugin lifecycle -> Plugin shutdown -> Fabric shutdown`。`FabricKernel` 在 plugin `build/start/ready` 前启动，向框架内建组件提供 bounded mailbox、成员、session、路由和 backpressure，在全部 plugin 停止后才关闭。Fabric 没有 plugin identity，不进入 plugin 依赖图，也不出现在 `Running::plugin_statuses()`。

Fabric 的 queue 同时限制 items 与 wire bytes，payload 用 `Bytes` 分段持有。membership 发布有界 immutable snapshot；Task、Event 和 Presence 只读 snapshot。低层 `NodeId`、session、ask/tell 和 work-selection 类型不由 `kxed::prelude` re-export。

## 协议表面

| 表面 | 开发者 API | 语义 |
|---|---|---|
| HTTP | axum Router、extractor、middleware | 收包进程直接执行和响应 |
| WebSocket | `Ws::recv/send/bind/join/leave/close` | 默认 HTTP upgrade，连接固定在接入进程 |
| TCP | `Tcp::recv/send/bind/join/leave/close`、`TcpFramer` | 默认 `u32le length + payload` |
| UDP | `Datagram`、`UdpCtx::reply/bind_addr` | 一数据报一次本机 handler，不保证交付 |
| Task | `#[task]`、`TaskService`、Now/At/After/Cron | 唯一后台工作模型 |
| Result dispatch | `#[dispatch] async fn` | 在可执行进程完成函数并返回 typed result |
| Event | `#[event]`、`emit()`、`#[on(T)]` | 每个活进程的订阅者各尝试执行一次 |
| 连接通知 | `push(uid, event)`、`broadcast(topic, event)` | 定位连接所在进程后写入客户端 queue |
| Resident | `#[resident]`、`ResidentRef::call/notify` | 每个 `(NAMESPACE, id)` 至多一个激活实例，调用串行，owner 由 HRW 现算 |

普通 HTTP、WebSocket、TCP 和 UDP 不为多进程转发。所有同步投递都是有界试探，容量、关闭、路由和尺寸问题通过 `Reject::Busy`、`Closed`、`PeerDead`、`NoRoute`、`TooLarge` 返回，不用无界 queue 隐藏压力。

## Plugin lifecycle

```text
dependencies -> build -> start -> ready -> admission
                                         |
shutdown <- reverse shutdown <- reverse drain <- stop admission
```

依赖图支持 concrete plugin dependency 和 typed capability dependency。一个 plugin 失败不会跳过其他 plugin。typed state 以 `Arc<T>` 属于当前 App。request pipeline 在启动时组装并 seal，热路径不扫描 plugin registry；`RequestContext` 携带 request id、deadline、cancellation 和一次性设置的 `Identity`。

## 进程能力

运行组件只由三个 typed switch 派生：`server.public.enabled`、`tasks.execution.enabled`、`tasks.scheduling.enabled`。

| 部署 preset | public | execution | scheduling |
|---|---|---|---|
| `app` | `true` | `true` | `true` |
| `public` | `true` | `false` | `false` |
| `background` | `false` | `true` | `true` |

preset 只描述部署 workload，不是 public enum、环境变量枚举、业务 API 或另一种 runtime。`background` 的 HTTP listener 只保留 `/healthz`、`/readyz` 和 `/metrics`。配置 `server.management.bind` 时这三个 endpoint 在运维端口提供；`server.public.enabled = true` 时同时从业务端口移除，`false` 时业务 listener 本身就是运维面，两个端口都提供。产品最多支持 32 个活进程，超过上限时 readiness fail closed。

声明了 `#[resident]` 的进程要求 `residents.hosting.enabled` 与 `tasks.execution.enabled` 同时为 `true`，因此这类应用不能直接用 `public` preset，必须显式关掉 `residents.hosting.enabled`。

## Task

`kxed-task` 是 Task 执行语义的唯一 owner。mode 恰好是 `Normal`、`Map`、`MapReduce`；trigger family 恰好是 `Now`、`At`、`After`、`Cron`，一次性使用 `InstanceTrigger`，Cron 使用独立的 `CronSchedule` 与 `CronHandle`。`TaskId` 对应用不透明。

Map 只能产生 Normal child，等待全部 child terminal 后结束，不执行 reduce；MapReduce 复用同一 child flow 再按 ordinal 通过有界流 reduce。payload 在 admission 编码一次为 `Bytes`，按实际 encoded bytes 取得 permit。

默认 Task assembly 为三种 mode 和四种 trigger 安装持久执行。应用通过 `tasks.storage` 选择 SQL 数据源，或用 `App::task_store` 注入存储，不按进程数量切换后端。共享数据库与 namespace 的实例自动领取工作。MapReduce 保存 mapper 完成态和有序子结果；图协调器领取前预留内存，等待 child 时释放执行槽。Cron 在事务中接纳 occurrence 并推进游标，重启后分批补跑。独立 `TaskService::new` 和未安装存储的 TaskPlugin 提供显式内存执行。容量、连接生命周期和恢复语义见 `capabilities/task/STORAGE.md`，业务副作用仍使用稳定业务键保证幂等。

## Resident 与放置

`kxed-resident` 是有状态长期实体的唯一 owner。归属由放置视图上的 HRW 现算，不复制、不存储、不 gossip；框架不搬运内存状态，`activate` 从业务存储重建，`deactivate` 决定落盘，`ctx.fence()` 供存储 CAS。`ResidentCtx` 与 `ResidentRef` 不暴露 `NodeId`、`Dest`、`FabricHandle` 或 owner 选择。

`ctx.fence()` 的高 32 位是本次激活时刻的 unix 秒，低 32 位是同秒自增。跨节点单调由前任在 release 应答里回报的 fence 高水位与至少 1 秒的 takeover window 共同保证，前提是集群时钟偏斜小于一个 takeover window。

多进程放置只在参与者看到同一份成员视图时有效：每个进程发布 `placement_view` 指纹，一致成员数达到 `fabric.placement.quorum`（seeds 非空必须 `>= 2`，N 进程取 `N/2 + 1`）才放置；未达 quorum 的进程拒绝新激活与接管，显式内存执行的 Cron owner 同样返回 `Unavailable`。持久 Cron 通过共享存储协调，不依赖 HRW owner。`Absent -> Activating` 只经过一个接管门控，takeover window 是 `max(lease_ttl + claim_grace, 1s)`；只有从未观察到远端成员的单进程部署，或视图稳定超过一个 takeover window，才跳过探测。`Timeout` 与 `Interrupted` 是终局，框架不重发；远端 owner 预算耗尽返回 `Busy` 而不是 `Unavailable`；notify 是 at-most-once 且只转发一跳。完整合同见 `docs/RESIDENT.md`。

## 退出

`Running::shutdown().await` 与 `App::run()` 的 signal 路径先关闭 admission 和 readiness，再逆序 drain/shutdown 全部 plugin，最后给 Fabric 独立退出窗口。plugin 总 deadline 12 秒，Fabric final shutdown 3 秒，部署终止窗口 20 秒。Task graph 在同一个 12 秒绝对窗口内 drain，`MailboxPlugin` 在关闭本机 route admission 前先驱动一次 Task completion barrier；Presence 的 drain 与 shutdown 各取 `min(剩余预算, 1 秒)`；单条 WS/TCP 普通 FIFO drain 最多 1 秒且不越过全局 deadline。持久 Task 保留未完成记录与定时项，由其他实例或重启后的进程重新领取；显式内存执行的 At/After timer 不做跨进程 handoff，越窗才到期的定时项结算为 `Cancelled`。已开始执行的同步 blocking closure 无法安全终止，超时后由进程级有界 worker 继续持有。

## 运维端点

`GET /healthz` 进程存活，`GET /readyz` 可接纳流量，`GET /metrics` Prometheus text exposition。发布 `resident_hosting` 的进程在放置面连续 degraded 超过 30 秒后 `/readyz` 返回 503。三个路径不进 sealed HTTP pipeline，官方 Security/Session/Auth/Authz transform 对它们不生效，改由框架固定的 4096 bytes 请求体上限与 5 秒超时保护。日志记录稳定 lifecycle、peer、kind、protocol 和错误类别，不记录 payload、body、uid 原值或 panic message。

## 合同文档

`docs/GUIDE.md` 从空目录到五种能力的教程，`docs/SPEC.md` 行为与完成面，`docs/DESIGN.md` 内核与协议设计，`docs/MODEL.md` 开发者心智模型，`docs/LAYOUT.md` 所有权与依赖方向，`docs/BENCH.md` 容量预算与证据，`docs/FABRIC-TRANSPORT.md` 传输边界，`docs/RESIDENT.md` 有状态实体放置与接管，`docs/LIVECELL.md` UI 底座，`docs/LIVECELL-COMPONENT.md` 自定义 sdui 组件，`docs/PLUGIN.md` 第三方 plugin 编写，`docs/REFERENCES.md` 外部引用清单，`SECURITY.md` 安全边界。
