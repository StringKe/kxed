# Raft 共识

[官方插件](README.md)

多个节点必须以相同顺序应用写入时，启用 `consensus`。从[共识账本示例](../../../examples/consensus-ledger/README.md)了解如何提交命令和读取结果。

## 快速接入

在 `kxed` 的 `features` 中加入 `consensus`，在应用启动时注册 `ConsensusPlugin::new(KvStateMachine::new())`。单机默认使用内存日志，重启后数据丢失。需要恢复时配置独立的 `consensus.data_dir` 或通过 `with_log_store` 提供持久化日志。

<!-- 不编译：在已注册 KvStateMachine 的异步处理函数中调用，client_id 和 seq 由应用持久化分配 -->
```rust,ignore
use kxed::plugins::consensus::{
    ClientRequestId, ConsensusHandle, KvCommand, KvQuery, KvStateMachine,
};

let handle = ctx.require_state::<ConsensusHandle<KvStateMachine>>()?;
let key = b"status".to_vec();
let id = ClientRequestId::new(client_id, seq);
handle.propose_idempotent(
    KvCommand::Put { key: key.clone(), value: b"ready".to_vec() },
    id,
).await?;
let value = handle.read(KvQuery::Get { key }).await?;
```

- 普通写用 `propose`，批量写用 `propose_batch`，每条命令可带独立请求标识。同一业务动作重试时复用原标识和原命令。去重表有容量上限，不能替代业务长期保存的唯一约束。
- `read` 在集群中通过 ReadIndex 确认多数派后读取。允许读到较旧状态时才用 `local_read`。
- 自定义状态机时，将时间、随机数等输入写入命令。同一日志在每个副本上都要产生相同结果。接口见[状态机定义](../src/consensus/state_machine.rs)和[共识句柄](../src/consensus/handle.rs)。

## 选择运行方式

| 组件 | 生产实现 | 本地验证 |
| --- | --- | --- |
| `ConsensusEngine<SM>` | `RaftEngine` 负责选主、日志复制和 ReadIndex 一致读 | `StandaloneEngine` |
| `ConsensusTransport` | `TcpConsensusTransport` 复用集群加密传输 | `InMemoryTransport`、`FaultNetwork` |
| `LogStore` | `FileWalLogStore` 保存预写日志、投票和快照，恢复时截断未写完的尾帧 | `MemoryLogStore`、`log_store_contract_tests` |
| `StateMachine` | 业务实现确定性的 `apply_batch`、`query`、`snapshot` 和 `install_snapshot` | `KvStateMachine` |

## 配置键与默认值（命名空间 `consensus`）

| 键 | 默认值 | 说明 |
| --- | --- | --- |
| `mode` | `"standalone"` | `"standalone"`（单机直通）或 `"cluster"`（多节点 Raft） |
| `node_id` | `1` | 节点稳定 ID，必须 `>= 1` |
| `listen_addr` | `null` | `cluster` 模式必填，共识私网 TCP 监听地址 |
| `peers` | `[]` | 对等节点列表 `[{ id, addr }]` |
| `data_dir` | `null` | WAL 与快照目录；`cluster` 模式未注入自定义 `LogStore` 时必填（fail-closed） |
| `psk` | `null` | 集群必填的预共享密钥，单机可省略。只要配置就必须非空，配置显示时脱敏 |
| `heartbeat_interval` | `"100ms"` | Leader 心跳间隔 |
| `election_timeout_min` | `"300ms"` | 最小随机选举超时（必须大于 `heartbeat_interval`） |
| `election_timeout_max` | `"600ms"` | 最大随机选举超时 |
| `snapshot_threshold` | `1000` | 触发自动快照的已应用日志条数（`0` 关闭自动快照） |
| `snapshot_chunk_bytes` | `262144` | 传输快照的分片大小，范围为 1 字节至 8 MiB |
| `max_batch_size` | `256` | 单次批量复制与组提交上限，范围为 1 至 65,536 |
| `rpc_timeout` | `"1s"` | 单次节点间 RPC 超时 |
| `proposal_timeout` | `"5s"` | 写提案与 ReadIndex 超时 |
| `dedup_capacity` | `10000` | 缓存 `(client_id, request_seq)` 对应的响应，最大 1,000,000 条，设为 0 关闭 |

切换到 `cluster` 时，逐节点核对[运行时校验](../src/consensus/config.rs)。

1. 每台节点设置固定且互不相同的 `node_id`、私网监听地址、独立日志目录和同一份集群密钥。通过应用现有的密钥来源注入密钥。
2. `peers` 只列其他节点，ID 不能为 0、不能重复，也不能包含本机。编程构造可用 `PeerConfig::new(node_id, addr)` 或 `PeerConfig::default().with_id(node_id).with_addr(addr)`。
3. 心跳和 RPC、提案超时必须大于零，选举上限不能低于下限。启动后用 `ConsensusHandle::status()` 逐台核对成员与任期，再从 Leader 提交一条带幂等标识的命令，检查一致读结果。

## 机器错误码

收到 `consensus_not_leader` 时先确认当前 Leader。遇到 `Indeterminate` 时命令可能已经提交，先检查业务状态，需要重试时沿用原来的 `ClientRequestId`。不要把超时当成写入失败的证明。

| 错误码 | 失败分类 | HTTP 状态码 | 触发场景 |
| --- | --- | --- | --- |
| `consensus_not_leader` | `NotExecuted` | `503` | 当前节点不是 Leader（可选附带已知 `leader_id`） |
| `consensus_no_quorum` | `NotExecuted` | `503` | 集群无可用多数派或尚未选出 Leader |
| `consensus_draining` | `NotExecuted` | `503` | 节点正在排空或已关闭 |
| `consensus_timeout` | `Indeterminate` | `504` | 提案或线性一致读超时，写操作结局未知 |
| `consensus_leadership_lost` | `Indeterminate` | `504` | 提案在途期间发生 Leader 切换 |
| `consensus_storage_failed` | `Settled` | `500` | 持久化日志或存储层读写失败 |
| `consensus_transport_failed` | `NotExecuted` | `503` | 节点间网络传输失败 |
| `consensus_codec_failed` | `Settled` | `400` | 状态机命令或帧编解码失败 |
| `consensus_config_failed` | `Settled` | `400` | 共识配置校验失败 |
| `consensus_transfer_failed` | `NotExecuted` | `503` | Leadership Transfer 失败 |
| `consensus_snapshot_failed` | `Settled` | `500` | 快照构建、校验或安装失败 |
| `consensus_not_started` | `NotExecuted` | `503` | 引擎尚未启动或句柄未绑定 |

## 运维命令

运行中的节点通过 `ConsensusHandle::status()` 查状态。[共识账本示例](../../../examples/consensus-ledger/README.md#运维命令)提供 `GET /status`。

装配 `ConsensusPlugin<SM>` 的应用还提供 `consensus status --json`。这条命令会在独立进程中启动插件，可能需要使用同一份日志目录和监听地址。仅在这些资源没有被运行中的服务占用时使用。先核对 `node_id`、`mode`、`members`、`role`、`term` 与 `leader_id`，再检查 `accepting_writes`。节点延迟时比较 `last_log_index`、`commit_index`、`last_applied` 和 `last_snapshot_index`。

主动制作快照和转移领导权分别调用 `handle.trigger_snapshot().await` 和 `handle.transfer_leadership(target).await`。
