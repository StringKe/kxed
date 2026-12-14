# Raft 共识

多个节点必须以相同顺序应用写入时，启用 `consensus`。从[共识账本示例](../../../examples/consensus-ledger/README.md)了解如何提交命令和读取结果。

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
| `psk` | `null` | 可选预共享密钥（`SecretString`，`config show` 自动脱敏） |
| `heartbeat_interval` | `"100ms"` | Leader 心跳间隔 |
| `election_timeout_min` | `"300ms"` | 最小随机选举超时（必须大于 `heartbeat_interval`） |
| `election_timeout_max` | `"600ms"` | 最大随机选举超时 |
| `snapshot_threshold` | `1000` | 触发自动快照的已应用日志条数（`0` 关闭自动快照） |
| `snapshot_chunk_bytes` | `262144` | 大快照流式传输分片大小 |
| `max_batch_size` | `256` | 单次批量复制与组提交上限 |
| `rpc_timeout` | `"1s"` | 单次节点间 RPC 超时 |
| `proposal_timeout` | `"5s"` | 写提案与 ReadIndex 超时 |
| `dedup_capacity` | `10000` | 客户端 `(client_id, request_seq)` 幂等去重表容量 |

编程构造集群对等节点时使用 `PeerConfig::new(node_id, addr)` 或 `PeerConfig::default().with_id(node_id).with_addr(addr)`。

## 机器错误码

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

装配 `ConsensusPlugin<SM>` 的应用自动获得内建运维命令：

- `consensus status`：输出本节点的 `node_id`、`mode`、`role`、`term`、`leader_id`、`commit_index`、`last_applied`、`last_log_index`、`last_snapshot_index`、`accepting_writes` 与集群成员列表 `members`（支持 `--json`）。
