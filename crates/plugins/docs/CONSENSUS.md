# 分布式共识

> 属于 [kxed](https://crates.io/crates/kxed) 共识与复制状态机组件（[官网](https://kxed.dev) | [源码](https://github.com/StringKe/kxed)）。

共识插件（`kxed-plugins` 的 `consensus` 特性）是 `kxed` 的第 3 层复制状态机与共识组件，面向需要强一致复制、批量组提交与可插拔存储层的业务场景（如轻量级分布式数据库或高吞吐复式账本服务）。

## 四大公开正交抽象

1. **`ConsensusEngine<SM>`**：共识协议内核抽象。内置纯 Rust 无 `unsafe` 的 `RaftEngine`（Leader 选举、Term/Vote 持久化、心跳、AppendEntries 批量日志复制与冲突回退、Quorum Commit、大快照流式安装、Leadership Transfer、Follower 写自动转发、幂等去重表、ReadIndex 线性一致读）与单机零配置直通的 `StandaloneEngine`。
2. **`ConsensusTransport`**：节点间传输抽象。内置 `TcpConsensusTransport` 直接复用 `kxed-runtime::cluster_transport` 安全帧传输底座（Noise `NNpsk0_25519_AESGCM_SHA256` 双向 PSK 认证握手 + AES-256-GCM record 加密防重放 + `u32` LE 长度前缀 `postcard` 帧 + 对等连接池复用），与 `fabric` 共享同一套私网加密传输原语；内存故障注入测试桩 `InMemoryTransport` 与 `FaultNetwork` 统一归入 `testing` 模块（可注入网络分区、节点宕机、丢包与延迟）。
3. **`LogStore`**：持久化日志、任期投票与快照存储抽象。内置 `FileWalLogStore`（顺序追加写 WAL + blake3 帧校验 + `sync_data` 组提交 + 崩溃后半写尾帧截断恢复），内存实现 `MemoryLogStore` 与 `log_store_contract_tests` 契约测试套件位于 `testing` 模块供自定义存储层验证。
4. **`StateMachine`**：面向批量提交的确定性业务状态机抽象（`apply_batch`、`query`、`snapshot`、`install_snapshot`）。内置开箱即用的 `KvStateMachine`（`Put`、`Delete`、`CompareAndSwap`、线性一致 `Get`）。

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
