# 运行模型

kxed 在同一份 Rust 业务代码里组合网络服务、后台任务、事件和有状态实体。构建出的同一个 binary 可以运行一个或多个进程。应用选择业务语义，框架选择执行位置。

本文解释如何选择能力及理解它们的边界。精确 API 与错误合同见 [产品规格](SPEC.md)，内部机制见 [实现设计](DESIGN.md)，可运行步骤见 [上手教程](guide/README.md)。

## 选择执行语义

| 需求 | 能力 | 完成的含义 |
| --- | --- | --- |
| 响应网络客户端 | HTTP、WebSocket、TCP、UDP | 接入进程运行 handler；协议决定响应与交付保证 |
| 提交可查询状态的后台工作 | Task | 接纳与完成分开；通过 handle 或 TaskId 查询结果 |
| 周期性创建任务 | Cron | 一个计划产生多个 occurrence，每次接纳有独立 TaskId |
| 拆分并行子任务 | Map | 等待子任务终态，返回计数摘要 |
| 拆分后聚合结果 | MapReduce | 按 ordinal 消费有界结果流并执行 reduce |
| 在执行进程计算并取回 typed result | Result dispatch | 等待函数结果或明确错误 |
| 通知订阅者 | Event | 缺省 `#[on(E)]` 只在 emit 所在进程执行一次，至多一次，不持久回放（带 `.within(&txn)` 时它与 `every_process` 订阅者在提交后至少一次）；`every_process` 订阅者在每个活进程各尝试处理一次；`ctx.emit` 为每个 `durable` 订阅者各接纳一个持久 Task，至少执行一次 |
| 操作同一个账号、房间或其他有状态实体 | Resident | 按业务 ID 定位 owner，同一实体的调用串行执行 |
| 向在线连接发送消息 | Presence、push、broadcast | 定位连接并写入有界发送队列，不是业务确认 |

Task、Event 和 Resident 使用不同生命周期。需要重启恢复的工作使用持久 Task；需要同一实体串行处理的工作使用 Resident；仅通知当前活进程订阅者的工作使用 Event，订阅者的副作用不能丢时把它声明为 `durable`。

## 一个进程与多个进程

普通请求在哪里接入，handler 就在哪里运行。增加进程会增加接入和执行能力，不自动把一个 handler 内部的串行计算拆开。需要并行处理的数据由业务使用 Map 或 MapReduce 显式分片。

`#[on(E, every_process)]` 订阅随进程数放大：N 个进程各执行一次，只用于刷新进程内缓存这类每个进程都要做的事。缺省订阅与 `durable` 订阅不随进程数放大，判据见 [扩容指南](SCALING.md#按进程数放大的订阅)。

新旧版本的进程在滚动发布期间互相调用。业务载荷按字段名编码，兼容只按 serde 规则判断：加字段写 `#[serde(default)]`，删字段直接兼容，改类型在解码时明确失败，不会错位，规则见 [SPEC 第 7.10 节](SPEC.md#710-载荷编码与兼容)。

默认 Task assembly 使用持久存储。共享数据库与 namespace 的实例自动领取工作，Cron 计划和图执行状态也在共享存储中协调。数据源由使用者配置，与进程数量无关。显式内存执行保留相同任务 API，但不提供整组进程停止后的恢复。详细限制见 [Task 存储协议](../capabilities/task/STORAGE.md)。

Resident 根据成员放置视图用 [HRW](GLOSSARY.md#框架内部机制) 选择 owner，视图要经 [quorum](GLOSSARY.md#部署与运维) 个成员确认才生效。放置面最多 32 个活进程，超出与扩容步骤见 [扩容指南](SCALING.md)。成员变化时，旧 owner 停用，新 owner 从业务存储重建实体。业务使用 `ResidentRef`，不选择 `NodeId`，也不搬运 Rust 内存。需要安全持久写入时，业务存储必须校验 fence。quorum 或接管条件不成立时调用返回 `Unavailable`，详见 [Resident](RESIDENT.md)。

扩容收益受可并行工作量、共享数据库、网络和硬件资源限制。同机增加进程与增加独立硬件资源是不同实验，性能结论必须声明资源条件。

## 状态放在哪里

| 状态 | 所有者 | 进程退出后 |
| --- | --- | --- |
| 已接纳的持久 Task、Cron 和图状态 | 配置的数据源 | 依据已提交记录接管与恢复 |
| 显式内存 Task、Event 和连接发送队列 | 当前进程 | 不持久恢复 |
| Resident 的业务数据 | 应用 service 与业务存储 | 新 owner 在 `activate` 中重建 |
| Resident 的激活实例与 mailbox | 当前 owner | 不复制内存，重新激活 |
| Livecell Rust component 与 session | 页面 owner | 按恢复合同重新挂载 |
| Livecell 可恢复字段与 URL | 浏览器快照和地址栏 | 重挂时重新授权并恢复允许字段 |
| Plugin state | 当前 App | 随 lifecycle 释放，由下一次启动重建 |

进程内 cache、session store 与限流计数也保持各自的进程边界。多实例共享数据必须选择相应共享服务：编入对应的 `session-redis`、`cache-redis`、`security-redis` 或 `cluster-backends` feature、注册 `RedisPlugin` 并设 `redis.url`，再把对应的 `backend` 写成 `redis`，它们才改用 Redis。框架不会把本地状态自动转换成分布式状态，注册了 `RedisPlugin` 也不改变缺省的进程内后端；集群里仍要按进程各存一份时，在 `fabric.allow_process_local` 里显式承认，否则启动失败。

## 接纳、结果与重试

接纳成功表示框架承担了该合同定义的工作，不表示业务已经完成。持久 Task 的接纳成功以数据库确认为准；确认丢失保留可查询的 TaskId，不能解释成未执行。

取消请求可能与终态提交竞争。超时只表示调用方在期限内没有取得结果，不能据此断言业务副作用没有发生。至少一次执行要求 handler 使用稳定业务键保证幂等。

容量不足会返回 `Busy`、503 或对应协议的有界错误。应用应限制重试次数和总 deadline，不能通过无界队列隐藏过载。公开错误语义见 [SPEC](SPEC.md)，容量与时间预算见 [LIMITS](LIMITS.md)。

## 组合与生命周期

`App::new()` 安装默认 framework assembly。可选官方集成与业务 Plugin 通过 `App::plugin` 加入同一依赖图。应用也可直接依赖 core、capability 和 plugin crate，自行建立组合根。facade 提供便利入口，不创建另一套类型。

Fabric 是内部执行底座，不是 Plugin。启动时先建立 Fabric，再启动 Plugin 图，最后开放接纳。退出时先停止接纳，等待已接纳工作，再释放 Plugin 资源，最后关闭 Fabric。

Plugin 在注册时 `declare` 依赖与顺序，生命周期是 `build -> start -> ready -> begin_drain -> drain -> shutdown`。`begin_drain` 与 `drain` 分两轮逆拓扑遍历，避免收尾中的工作失去下游服务。async task 由所属 Plugin 管理；已开始的同步 blocking closure 无法抢占，必须由操作自身限制耗时。

使用 `Running::shutdown().await` 或 `App::run()` 的信号退出路径等待清理完成。`Drop` 不能替代可等待的完整退出。编写 Plugin 见 [Plugin 指南](PLUGIN.md)。

## 配置与部署

所有配置进入一个 typed `ConfigRepository`。配置决定 listener、资源地址、容量和本进程开启的能力，不进入业务类型或 handler 分支。来源、默认值与错误处理见 [配置参考](CONFIGURATION.md)。

`app`、`public` 和 `background` 是部署 preset，选择同一 binary 的不同运行能力，不是三种应用或公开节点类型。部署步骤见 [部署指南](../deploy/README.md)。

同一个 binary 带子命令启动时不提供服务，而是执行一条运维命令后退出，例如查看死信或执行迁移。这个命令进程读服务用的同一份配置，但不领取 Task、不排 Cron、不托管 Resident、不接公开连接，也不加入集群。写进共享存储的操作照常生效，由服务进程接着执行；依赖在线连接或集群视图的调用只看到命令进程自己，所以在命令里在线查询为空，`push`、`broadcast`、Resident 调用与 `#[dispatch]` 被拒绝。各项调用的结局见 [运维命令教程](guide/09-commands.md#命令进程里各能力的结局)，分发规则与命令的两档见 [SPEC 第 2 节](SPEC.md#2-应用依赖和入口)。

## Livecell、SDUI 与 Fly

Livecell 负责组件生命周期、浏览器协议、事件和状态恢复。SDUI 提供字段、布局、表格、动作和导航基础组件。独立 Fly crate 组合 Resource、CRUD、关联和 service 调用。

服务端同步 render，异步取数发生在 mount 或 event。浏览器保留纯 UI 状态，可分享查询进入 URL。身份和数据权限始终在服务端确定，隐藏按钮不等于授权。

多实例下，Livecell 请求透明转发到页面 owner。owner 消失后恢复允许的字段和 URL，不恢复 Rust 私有内存或进行中的上传。业务写入的幂等不能依赖页面生命周期。具体合同见 [Livecell](LIVECELL.md)、[SDUI](SDUI.md) 与 [Fly](FLY.md)。
