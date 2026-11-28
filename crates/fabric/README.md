# Fabric 多进程传输层（`kxed-fabric`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-fabric` 是单进程（`N=1`）与多进程（`N>1`）共用的有界通信与放置运行时，提供 gossip 成员发现、Noise 加密 TCP 会话、信用流控、ask / ack 槽位与 HRW 放置计算。日常使用 `kxed` 主包开发时，Fabric 在 `PluginManager` 启动前自动就绪并在所有插件停止后最后关闭，业务代码无需直接调用（上层用法见 [Result dispatch 教程](../../docs/guide/11-dispatch.md)，底层设计见 [FABRIC 实现设计](docs/FABRIC.md) 与 [传输选型](docs/FABRIC-TRANSPORT.md)）。

## 独立引入

日常应用直接依赖 `kxed = "0.0.1-alpha"` 即可（见[仓库 README 快速开始](../../README.md#快速开始)）。自建宿主需要单独依赖本包时，在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-fabric = "0.0.1-alpha"
```

`N=1` 下本机调用直通进程内有界信箱，扩容到 `N>1` 后才建立跨节点私网加密会话。若最后一个公开 `FabricHandle` 未调用 `shutdown_by` 即被丢弃，运行时会立即触发紧急关停并取消全部内部协程。

## 模块速查表

| 模块 | 职责 |
| --- | --- |
| `handle`、`inbound` | `FabricHandle` 公开收发接口、wire kind 准入控制、在途租约计数与 `shutdown_by` 有序停机 |
| `types`、`codec`、`parts` | `NodeId`、`Dest`、`TopicId`、容量常量、帧编解码与 `EnvelopeParts` / `ReplyParts` 零拷贝分段 |
| `session`、`wire_shape` | TCP 会话生命周期、`Noise_NNpsk0` 握手与 AES-256-GCM 记录层、Hello 载荷形状指纹表 `FabricWireShape` |
| `membership`、`auth` | UDP gossip 成员视图、AES-256-GCM 报文封装与防重放窗口，以及由 `fabric.psk` 派生的会话与组密钥 |
| `ask_table`、`budget`、`task_gate` / `task_load` | 16 分片 ask/ack 槽位与 10ms 超时轮、字节背压预算、Task 准入闸门与负载快照 |
| `placement` | HRW 放置计算、视图指纹、quorum 多数派判定与进程代次 `Pinned` 标签 |
| `config`、`metrics` | `FabricSettings` 配置校验与 Prometheus 指标渲染 |

## 协议版本、通道编号与容量上限

- **通道编号（`kind: u16`）**：`0..=32`（`KIND_RESERVED = 32`）归框架内部保留，其中 `KIND_PLUGIN_SESSION`（29）专供具备 `PUBLIC_CONNECTIONS` 的插件转发会话流量（drain 期间放行存量会话并支持独立 metadata 段）；`33..=65535` 归宿主使用（`#[dispatch]` 共用 33，Task、Event 与 Resident 按声明名派生 64 位键）。
- **协议版本与形状诊断**：`HELLO_VERSION`（当前为 18）覆盖握手、帧结构与 gossip 键值，版本不同的节点无法建连（跨版本须整批升级）；Hello 最多携带 4096（`MAX_WIRE_SHAPES`）条形状指纹，两端同 ID 指纹不符时仅记 warn 并累加 `kxed_fabric_wire_shape_mismatch_peers`，不阻断通信。
- **链路追踪透传**：Tell 与 Ask 帧可通过 `FabricHandle::traced(trace)` 置位 `FLAG_HAS_TRACE`（`1 << 4`），在 42 字节帧头后附带 25 字节（`TRACE_LEN`）追踪上下文写入接收端 `Envelope::trace`。
- **编译期硬上限**：集群最多 32 个节点；单帧 payload 上限 64 KiB、metadata 上限 2 KiB；入站队列 256 条、单会话预算 8 MiB；全进程 ask 与 ack 各 1024 槽（单对端上限 256）；控制队列 32、回复队列 256；初始信用 256（含 1 条放置探针专槽）、归还批 32；合批写出门槛 32 帧或 64 KiB。

## 在线推送、放置门控与加密约束

- **按用户 `push_user`**：本地路由表命中时直接入队；未命中时触发最多 1 秒收敛扇出（同 `uid` 每秒最多扇出 4 次），任一节点接纳即成功，全员无路由回 `Rejected(NoRoute)`，繁忙或断连回 `Rejected(Busy)`，超时无确认回 `Unconfirmed`（可能已送达，不可盲目重发）。
- **失效检测与 Quorum 门控**：`fabric.detector.deletion_grace` 默认 `15m`（范围 `1m` 至 `dead_node_grace + 10m`）。一致成员数不足 `fabric.placement.quorum` 时放置进入 `degraded`（含 `Empty`、`OverLimit`、`Quorum`、`QuorumUndersized`），拒绝新激活与接管；确认真实缩容后调用 `FabricHandle::reset_peak_live_nodes`（主包为 `Running::reset_fabric_peak_live_nodes`）复位高水位 `kxed_fabric_peak_live_nodes`。
- **PSK 加密要求**：所有跨机 TCP 与 UDP 流量强制加密且不绑定源 IP（支持穿透 NAT）。任一 `bind` 或 `advertise` 为非回环地址时，`fabric.psk` 必填且不少于 32 UTF-8 字节（`MIN_PSK_BYTES`）；不停机换钥通过 `fabric.psk_accept` 三阶段完成，见 [密钥轮换](docs/FABRIC-TRANSPORT.md#密钥轮换)。

本地生成 API 文档：

```bash
cargo doc --locked -p kxed-fabric --open
```
