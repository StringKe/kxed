# 运行模型

kxed 把业务契约、网络协议、持久任务、领域事件与有状态实体整合在同一份 Rust 代码中。编译出的单个可执行文件既能零外部依赖跑成单机后端，也能直接起成多个对等进程组成集群：业务代码只描述「做什么」，框架负责「在哪个节点执行」。

```mermaid
flowchart LR
    code["一份 Rust 业务代码"] --> bin["单个可执行文件"]
    bin --> n1["单机：1 个进程包揽接入与后台"]
    bin --> nn["集群：N 个对等进程经 Fabric 自动互联"]
```

## 什么业务需求该选哪种能力

动手写业务前，直接按下表选定执行模型：

| 业务需求 | 选用能力 | 执行与完成语义 | 入口文档 |
| --- | --- | --- | --- |
| 常规增删改查、分页列表与实时事件流 | `Procedure`（`#[query]` / `#[mutation]` / `#[subscription]`） | 同一函数自动暴露 REST 路由、`/_rpc` 与 `/_rpc/ws`，走完 8 步鉴权校验流水线后执行 | [Procedure 指南](PROCEDURE.md) |
| 第三方 Webhook 验签、文件流上传、HTML 渲染或自定义二进制帧 | 原生 `HTTP` / `WebSocket` / `TCP` / `UDP` | 在接入该网络连接的进程本地直接运行 handler | [HTTP 参考](HTTP.md)、[WebSocket 参考](WEBSOCKET.md) |
| 耗时后台处理、失败自动退避重试、进程重启不丢的任务 | `Task` / `Cron` / `Map` / `MapReduce` | `submit` 写入持久存储即返回 `TaskId`；后台空闲节点按租约领取执行，Cron 全集群防重触发 | [Task 说明](../capabilities/task/README.md)、[队列教程](guide/04-tasks.md) |
| 把重 CPU 或隔离计算派发给工作节点并同步等待返回值 | `Result dispatch`（`#[dispatch]`） | 调用方阻塞等待本机或远程工作进程跑完函数并返回强类型结果 | [算力分发教程](guide/11-dispatch.md) |
| 模块间发布领域事件解耦 | `Event`（`#[on]`） | 默认在本进程跑一次；标 `every_process` 在每个存活进程各跑一次；标 `durable` 转为持久 Task 至少执行一次 | [Event 合同](../capabilities/event/docs/EVENT.md) |
| 同一个房间、对局或账户的内存状态严格串行读写 | `Resident`（`#[resident]`） | 按业务键哈希选出全集群唯一 owner 节点，发往同一实例的调用排队串行执行 | [Resident 合同](../capabilities/resident/docs/RESIDENT.md)、[实体教程](guide/06-residents.md) |
| 向在线客户端主动单播通知或按房间主题广播 | `Presence`（`push` / `broadcast`） | 查全集群在线位置表，跨节点投递到持有目标连接的进程有界发送队列 | [WebSocket 推送](WEBSOCKET.md#推送与广播) |
| 不用前端打包链路编写实时交互页面或完整多租户管理后台 | `Livecell` / `SDUI` / `Fly` | 服务端持有组件状态并下发增量 DOM 补丁；Fly 直接提供 CRUD、RBAC 与审计后台 | [Livecell](../plugins/livecell/engine/README.md)、[Fly 后台](../plugins/livecell/fly/README.md) |

> [!TIP]
> 区分三种核心后台机制只需看一句话：要求**落盘不丢、失败重试**选 `Task`；要求**同一业务 ID 全局单实例串行改内存**选 `Resident`；只需**顺手通知当前在线进程刷新本地缓存**选 `Event`。遇到陌生概念可随时查 [术语表](GLOSSARY.md)。

## 单进程与多进程怎样协同

### 多个进程怎样组成一个集群

同一个 binary 启动多个进程（上限 32 个活进程）时，各节点完全对等、无中心主节点，内部均包含相同的四层结构：

```mermaid
flowchart TB
    client["外部客户端"] --> lb["反向代理 / 负载均衡"]
    lb --> node["对等进程 A · B · C（同一份 binary）"]
    subgraph inside["每个进程内部结构"]
        l1["1. 接入层：REST · /_rpc · HTTP · WS · TCP · UDP"] --> l2["2. 能力层：Procedure · Task · Event · Resident · Presence"]
        l2 --> l3["3. Fabric：gossip 成员发现 + 加密 TCP 内部转发"]
        l2 --> l4["4. 共享存储：PostgreSQL / MySQL / Redis / S3"]
    end
    node --- inside
```

节点启动后通过 `fabric.discovery.mode`（加密组播信标或共享 SQL / Redis 心跳表）或 `fabric.seeds` 自动同步在线成员表并建立全网状加密会话。业务代码里的 `ctx.call(..)`、`ctx.resident(..).call(..)`、`ctx.submit(..)` 与 `ctx.push(..)` 在单机与多机下写法完全相同，由框架透明决定本机直跑还是跨进程转发（底层机制见 [Fabric 设计](../crates/fabric/docs/FABRIC.md)）。

### 一个 HTTP 请求怎样流转

当客户端请求落到进程 A，而目标房间 `lobby` 的当前负责节点（owner）在进程 B 时，框架自动在内部完成路由转发：

```mermaid
%%{init: {"sequence": {"width": 104, "actorMargin": 24, "diagramMarginX": 12, "noteMargin": 8}}}%%
sequenceDiagram
    participant C as 客户端
    participant A as 进程 A（接入请求）
    participant B as 进程 B（lobby 的 owner）
    C->>A: POST /rooms/lobby/say
    Note over A: 完成鉴权与参数校验<br/>HRW 哈希算出 lobby 归 B 托管
    A->>B: Fabric ask 转发调用
    Note over B: lobby 实例邮箱串行执行
    B-->>A: 返回强类型应答
    A-->>C: 200 OK JSON
```

handler 内不同调用的实际执行位置如下：

| 代码调用 | 实际执行节点 | 跨进程行为 |
| --- | --- | --- |
| 普通逻辑、查数据库、发外部 HTTP | 接收请求的当前进程 | 不跨节点 |
| `ctx.resident::<R>(id).call(msg)` | 该 `id` 对应的唯一 owner 进程 | 经 HRW 哈希定位节点，走 Fabric 串行调用 |
| `ctx.submit(task)` | 任意开启 Task 执行面的空闲进程 | 先落入共享数据库或 Redis，再由 worker 领取 |
| `ctx.emit(event)` | 当前进程、全部活进程或持久队列 | 按订阅者的 `#[on]` 模式分发 |
| `ctx.push(uid, ev)` / `ctx.broadcast(topic, ev)` | 持有目标客户端长连接的进程 | 查 Presence 路由表后经 Fabric 投递 |

### 长连接推送怎样跨进程送达

WebSocket 连接在握手成功后始终锚定在接入它的进程上，不跨节点迁移套接字；其他进程通过内置 Presence 位置表向它推消息：

```mermaid
flowchart LR
    caller["进程 B 调 push(u1) 或 broadcast(room)"] --> route{"Presence 选路"}
    route -- "push 单播" --> owner["直发持有 u1 连接的进程 A"]
    route -- "broadcast 广播" --> all["扇出到全部活进程并分发给本机订阅者"]
    owner --> queue["写入连接有界发送队列"]
    all --> queue
```

发送队列有明确容量上限，写满时立即返回 `Busy`；调用返回 `Ok` 代表消息已进入目标进程发送队列，若业务要求客户端必达确认，应配合持久 `Task` 或 `#[subscription(delivery = "reliable")]`。

## 状态归属与故障恢复

不同状态在进程重启或节点扩缩容时的恢复行为如下：

| 状态类别 | 存放位置 | 所在进程退出后的行为 |
| --- | --- | --- |
| 持久 `Task`、`Cron` 与分片任务进度 | 共享 SQL 数据库或 Redis | 租约到期后由其他存活进程自动接管续跑 |
| `Resident` 的业务状态 | 应用数据库（内存仅作热缓存） | 新 owner 首次被调用或按 roster 唤醒时执行 `activate` 读库重建 |
| `Livecell` 页面交互状态 | 页面 owner 进程内存 + 浏览器快照 | 浏览器自动携带允许恢复的表单值与 URL 重挂到存活节点并重新鉴权 |
| 显式内存 Task、普通 Event、连接发送缓冲 | 当前进程内存 | 随进程退出释放，不跨节点恢复 |

> [!IMPORTANT]
> 多进程部署时，`Session`、`Cache` 与请求限流默认仍为单机内存实现，必须切到 Redis / 数据库共享后端（或在 `fabric.allow_process_local` 中显式声明按进程独立）；同时留意 `#[on(E, every_process)]` 会在 N 个节点各执行一次。完整改造清单见 [扩容指南](SCALING.md#扩容前后对照)。

异步与跨节点调用统一遵循三条工程边界：

- **接纳不等于跑完**：`ctx.submit` 返回成功仅代表任务已落盘，执行结果需通过 `TaskId` 查询或等待。
- **超时不等于未执行**：跨节点调用或外部请求超时后，对端可能仍在完成写入，至少一次投递的处理器需保持业务幂等。
- **过载立即快速失败**：连接槽、队列或并发配额耗尽时直接返回 `Busy`（HTTP 503），不靠无界排队拖垮内存（上限见 [容量与期限上限](LIMITS.md)）。

## 请求管线与进程生命周期

入站 HTTP 请求穿过最外层并发守卫后，固定按由外向内的 6 个阶段执行（未启用的插件阶段零开销跳过）：

```mermaid
flowchart LR
    guard["并发守卫与 Request ID<br/>满载返 503"] --> s1["1. ErrorPages<br/>错误页格式化"]
    s1 --> s2["2. Security<br/>限流 · CSRF · CORS"]
    s2 --> s3["3. Session<br/>Cookie 会话读写"]
    s3 --> s4["4. Authentication<br/>解析 Token / Session / JWT"]
    s4 --> s5["5. Authorization<br/>路径级 RBAC 裁决"]
    s5 --> s6["6. ApplicationHooks<br/>业务中间件 -> Handler (超时 504)"]
```

同一个应用 binary 按命令行参数分两种运行形态：不带子命令（或 `serve`）作为**服务进程**常驻运行；带 `migrate`、`routes`、`config check` 等子命令作为**命令进程**执行一次性运维任务后立即退出，不监听业务端口也不加入集群（见 [产品规格第 2 节](SPEC.md#2-应用依赖和入口)）。服务进程的启动与停机严格按依赖图正序初始化、逆序排空：

```mermaid
flowchart LR
    up1["启动：1. Fabric 组网"] --> up2["2. Plugin 校验配置与建连"] --> up3["3. 封口管线并启动后台"] --> up4["4. admit 开放流量"]
    dn1["停机：1. draining 停接新流量 (/readyz 503)"] --> dn2["2. 逆序排空在途请求与任务"] --> dn3["3. 释放连接池并关闭 Fabric"]
```

## 服务端交互界面（Livecell · SDUI · Fly）

当应用采用纯 Rust 渲染实时交互界面时，三层各司其职：`Livecell` 负责服务端组件生命周期与浏览器增量 DOM 更新，`SDUI` 提供表单、表格、弹窗等标准组件，`Fly` 在此之上组装出带多租户、权限与审计的完整管理后台。

```mermaid
%%{init: {"sequence": {"width": 104, "actorMargin": 24, "diagramMarginX": 12, "noteMargin": 8}}}%%
sequenceDiagram
    participant B as 浏览器
    participant N as 任意接入进程 N
    participant O as 页面 owner 进程 O
    Note over O: 首屏挂载在 O，签发含 owner 标识的令牌
    B->>N: 用户点击按钮事件落到 N
    N->>O: Fabric 转发事件到 O（若 O 已下线则通知浏览器重挂到 N）
    O-->>N: 更新组件状态并返回 HTML 增量片段
    N-->>B: 前端自动 morph 局部刷新 DOM
```

页面内存仅保存当前视图的交互状态；需要跨节点容灾的全局唯一业务状态请放入 [Resident](../capabilities/resident/docs/RESIDENT.md)。界面层细节见 [Livecell](../plugins/livecell/engine/docs/LIVECELL.md)、[SDUI](../plugins/livecell/sdui/docs/SDUI.md) 与 [Fly](../plugins/livecell/fly/docs/FLY.md)。
