# kxed-fabric

`kxed-fabric` 是可独立依赖的有界本机与多进程 transport runtime，提供 membership、session、codec、credit、ask/ack、routing、backpressure 与 shutdown substrate。N=1 与 N>1 使用同一实现。

```toml
[dependencies]
kxed-fabric = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)。`chitchat` 补丁副本改名为 `kxed-chitchat`，作为 path 依赖随 git 依赖一起解析，不需要补丁表。

应用可以直接组合这个 package，也可以使用 `kxed` facade 提供的官方默认组合。业务代码不需要暴露进程身份或成员选举。

Fabric 不是 N>1 专用模式，也不是 Plugin。N=1 的本机操作走 bounded mailbox；增加相同 binary 后，同一套实现才为显式跨进程操作建立私网 session。`FabricKernel` 在 Plugin lifecycle 之前启动，在全部 Plugin 停止之后最后关闭。

## 模块职责

| 模块 | 所有权 |
|---|---|
| `types` | wire kind 常量、`NodeId`、`Dest`、`TopicId` 与全部容量常量 |
| `codec` | 帧编解码 |
| `session` | TCP session 生命周期、Noise 握手与加密 record 层、hello 交换与 presence table |
| `wire_shape` | Hello 形状表 `WireShape`：按 id 比对两端声明的 payload 形状指纹 |
| `membership` | 成员视图与 gossip，gossip datagram 的 AEAD 封装与重放窗口 |
| `handle` | `FabricHandle` 公开面、kind 准入策略与有序退出 |
| `ask_table` | ask 槽位与相关性匹配 |
| `placement` | HRW 放置、视图指纹、quorum 判定与 Pinned tag |
| `auth` | 由 `fabric.psk`（或回环默认 key）派生 Noise PSK、gossip 组密钥与密钥标识 |
| `budget` / `task_gate` / `task_load` | 背压预算与 Task 准入闸门 |
| `inbound` | 入站 lease 与 idle 收敛：mailbox 与 Resident 两类在途计数，关闭后拒绝新进入 |
| `parts` | `EnvelopeParts` 与 `ReplyParts` 的分段帧形状 |
| `config` | `FabricSettings` 与 typed 配置解析 |
| `metrics` | 计数与快照 |

## wire kind 区间

`kind` 是完整 `u16`，但分成两段，边界是 `KIND_RESERVED = 32`。

`0..=32` 归框架，已经占满：`KIND_JOB_STEAL` 到 `KIND_PLACEMENT_VIEW` 用掉 1 到 30，31 是运维快照 `KIND_NODE_STAT`，32 是哨兵。下一个需要 wire kind 的框架能力要么复用某个已有 kind 的 op 判别式，要么提升 `KIND_RESERVED`，后者是 wire 不兼容改动。

`33..=65535` 归宿主：`#[dispatch]` 共用 `DISPATCH_KIND = KIND_RESERVED + 1`，Task、Event 与 Resident 按名字派生的键区分，不再占用独立 kind。

`KIND_JOB_STEAL` 是保留 kind，没有生产者。

## wire 版本与形状表

`HELLO_VERSION`（当前为 14）覆盖明文 preamble、Noise 参数、Hello、全部帧、放置探针 payload、gossip header 与 kv、kind/flag 编号。`src/tests/wire_golden/mod.rs` 把这些字节逐段钉成 golden，并把它们的 blake3 指纹（同目录 `pinned.rs`）钉在 `HELLO_VERSION` 上；改动任何一段都必须抬升版本并追加新的指纹项。版本不同的进程建不成 session，只能整批替换。

宿主用 `FabricHandle::boot_gated_with_wire_shapes` 声明至多 `MAX_WIRE_SHAPES`（4096）条 `WireShape { id, shape }`，随 Hello 交换。形状表只做诊断：业务载荷按字段名编码，形状不同的两端照常收发，不参与选 peer 与拒绝。两端都声明且形状不同的 id 写一条 warn，存在不符项的 session 数是 gauge `kxed_fabric_wire_shape_mismatch_peers`。只有一端声明的 id 不算不符。

Tell 与 Ask 帧可以携带 `TRACE_LEN`（25）字节 trace context：header flag `FLAG_HAS_TRACE`（`1 << 4`）置位时，这 25 字节紧跟在定长 header 之后、destination 之前，接收端原样放进 `Envelope::trace`。Fabric 不解释内容，与 tracing 类型的转换由调用方完成；发送端经 `FabricHandle::traced(trace)` 返回的 `Traced` 调用同名的 `tell`、`tell_acked`、`ask`、`push_user` 等方法。其他帧类型带这个 flag 按 `BadFlags` 拒绝。

`KIND_PLUGIN_SESSION`（29）是保留段里唯一留给 plugin 会话流量的槽位。Fabric 只对它保证三条通用属性：承载它的进程必须具备 `PUBLIC_CONNECTIONS`；drain 期间继续放行以服务既有会话，新建由业务层自己拒；路由头允许走独立的 metadata 段。Fabric 不认识占用它的 plugin 的报文语义，plugin 侧自己声明同一个编号并用编译期断言与这里绑定。

## 容量

全部是编译期常量，不走配置：单帧 payload 上限 64 KiB、metadata 上限 2 KiB；应用入站队列 256；ask 与 ack 各 1024 槽；控制队列 32、回复队列 256（等于初始信用）；初始信用 256、信用批 32；批量发送 32 帧或 64 KiB 先到为准；集群上限 32 个节点。

## 按 uid 推送

`FabricHandle::push_user` 是按 uid 推送的入口，结局是 `Ok` 或 `UserPushError`。presence 表里已有 canonical owner 时只入队、不等 ack。还没有 route（bind 之后 Presence Put 尚未传到本机）时向全部候选扇出并等 ack，上限 1 秒：任一候选收下即 `Ok`；全部候选回 NoRoute 是 `Rejected(NoRoute)`；有候选 Busy、Closed、PeerDead，acked 扇出在途额度已满，或有成员却没有可投递候选时是 `Rejected(Busy)`；有超时或断连且没有成功是 `Unconfirmed`，帧可能已经送达，调用方不能按未送达重发。

同一 uid 在 1 秒窗口内最多扇出 4 次，之后的推送被抑制。全部候选在窗口内确认过 NoRoute 时被抑制的推送报 NoRoute，否则报 Busy；本机收到该 uid 的 Presence Put 时确认记录作废。

## 放置与 degraded

放置只在参与进程看到同一份成员视图时有效。每个进程发布自己的视图指纹，与本机一致的成员数达到 `fabric.placement.quorum` 才放置。

`DegradedReason` 有四种。`Empty` 是候选集为空。`OverLimit` 是本机越过 `MAX_NODES`。`Quorum` 是同视图成员数不足。`QuorumUndersized` 是 quorum 配置持续不大于活节点数的一半。这种配置下对称分区时两侧都能凑满 quorum，唯一 owner 不再有保证，所以直接 fail-closed 而不是假装可用。

degraded 期间新激活与接管一律 `Unavailable`。

`QuorumUndersized` 的告警口径是活节点数高水位 `kxed_fabric_peak_live_nodes`。对端优雅退出（发出 Departing）时高水位降一格，滚动更新与计划内缩容后告警自行回落；crash、分区与 SIGKILL 不降，缩容后调用 `FabricHandle::reset_peak_live_nodes`（facade 为 `Running::reset_fabric_peak_live_nodes`）复位。

Fabric 只有一条加密 wire 路径。TCP 先交换明文 preamble（`KXEN` 与版本），再做 `Noise_NNpsk0_25519_AESGCM_SHA256` 握手；Hello、接纳确认与其后全部帧都走 AES-256-GCM record 层，具备机密性、完整性与前向保密，重放、重排、丢失或篡改的 record 让 session 以 `protocol` 原因关闭。gossip datagram 用 PSK 与集群名派生的组密钥做 AES-256-GCM 封装，并按发送方计数器过重放窗口。密钥不绑定 TCP 地址，节点间路径可以经过 DNAT 或 SNAT。

`fabric.psk` 至少 `MIN_PSK_BYTES`（32）字节，按 UTF-8 字节计。任一 cluster 或 gossip 的 bind、advertise 不是回环地址（含 `0.0.0.0`）时必须配置 PSK，否则启动失败；四个端点都在回环时可以不配，仍走同一条加密路径，不与任何配置的 PSK 互通：`seeds` 为空且 cluster、gossip bind 都没显式写时，`FabricSettings::from_env` 与 `from_repository` 填入进程内随机生成的 PSK，同机进程无法入网；配了 seeds 或显式 bind 时使用公开常量派生的回环默认 key，同机进程都能用它入网。持有 PSK 的任一进程都能加入 mesh 并冒充其他成员，端口仍应限制在可信私网。密钥是全集群共享的静态值，轮换期间用只接收的 `fabric.psk_accept` 过渡，流程见仓库 `docs/FABRIC-TRANSPORT.md` 的密钥轮换。

调用 `FabricHandle::shutdown_by` 执行带 deadline 的有序退出，并返回是否在预算内完成。最后一个公开 `FabricHandle` 被释放而未显式退出时，runtime 会执行 emergency stop，取消并释放内部 owned task；内部 task 使用 detached handle，不会反向延长公开 owner 的生命周期。

API 文档在本地用 `cargo doc --locked -p kxed-fabric --open` 生成。
