# 共识与复制状态机

本篇用 `ConsensusPlugin` 挂载内置 `KvStateMachine`，实现单机直通写入、线性一致读与 3 节点 Raft 集群配置切换。

## 编写键值写入与读取接口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)。

第 1 步，新建 `Cargo.toml`，启用 `consensus` 特性：

```toml
[package]
name = "guide-consensus"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["consensus"] }
```

第 2 步，注册 `ConsensusPlugin::new(KvStateMachine::new())` 并通过 `ConsensusHandle` 读写，写 `src/main.rs`：

```rust
use kxed::plugins::consensus::{
    ConsensusHandle, ConsensusPlugin, KvCommand, KvQuery, KvQueryResponse, KvStateMachine,
};
use kxed::prelude::*;

async fn put_value(
    ctx: AppCtx,
    Path((key, value)): Path<(String, String)>,
) -> Result<&'static str, AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<KvStateMachine>>()?;
    handle
        .propose(KvCommand::Put {
            key: key.into_bytes(),
            value: value.into_bytes(),
        })
        .await?;
    Ok("stored\n")
}

async fn get_value(ctx: AppCtx, Path(key): Path<String>) -> Result<String, AppErr> {
    let handle = ctx.require_state::<ConsensusHandle<KvStateMachine>>()?;
    let KvQueryResponse::Value(found) = handle
        .read(KvQuery::Get {
            key: key.into_bytes(),
        })
        .await?
    else {
        return Ok("missing\n".to_owned());
    };
    let text = found
        .and_then(|bytes| String::from_utf8(bytes).ok())
        .unwrap_or_else(|| "missing".to_owned());
    Ok(format!("{text}\n"))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(ConsensusPlugin::new(KvStateMachine::new()))
        .routes(|router| {
            router
                .route("/kv/{key}/{value}", post(put_value))
                .route("/kv/{key}", get(get_value));
        })
        .run()
        .await
}
```

- 默认配置为 `consensus.mode = "standalone"`，单机零配置直接执行状态机命令。
- 业务需要自定义强一致状态时，实现 `StateMachine` trait 并传入 `ConsensusPlugin::new(my_sm)` 即可复用底层 WAL、快照与 Raft 复制。

## 验证

启动服务：

```bash run
cargo run
```

写入键值对并执行线性一致读取：

```bash exec
curl --fail --silent -X POST http://127.0.0.1:8080/kv/city/tokyo
curl --fail --silent http://127.0.0.1:8080/kv/city
```

预期输出：

```text output
stored
tokyo
```

## 3 节点 Raft 集群配置

不改业务代码，只需为 3 个节点分别提供各自的 `consensus` 配置即可组网选主（node 2、node 3 对应调整 `node_id`、`listen_addr`、`data_dir` 与 `peers`，并指定不同的 `server.http.bind`）：

节点 1 的共识配置文件示例如下：

```toml
# config/consensus.toml（节点 1；节点 2 与节点 3 对应替换 node_id、listen_addr、data_dir 与 peers）
mode = "cluster"
node_id = 1
listen_addr = "127.0.0.1:19101"
data_dir = "./data/consensus-node1"
psk = "replace-with-shared-cluster-secret"
snapshot_threshold = 1000

[[peers]]
id = 2
addr = "127.0.0.1:19102"

[[peers]]
id = 3
addr = "127.0.0.1:19103"
```

- **自动写转发与线性读**：Follower 收到的 `propose` 写请求会自动透明转发给当前 Leader 执行；`read` 在集群模式下经 ReadIndex 确认多数派后读取，保证线性一致性。
- **状态巡检**：运行 `./app consensus status --json` 可查看本节点角色、任期、Leader、commit/applied 进度与成员列表；完整 3 节点账本集群见 [`examples/consensus-ledger`](../../examples/consensus-ledger/README.md)。

## 与 Fabric、StateMachinePlugin 的选型边界

| 能力 | 适用场景 | 持久化与一致性方式 |
| --- | --- | --- |
| `ConsensusPlugin`（本篇） | 零外部数据库的分布式元数据、配置中心或高吞吐自托管账本 | 内置 Raft 协议 + 本地 WAL / 快照 + ReadIndex 线性一致读 |
| Fabric 多实例集群（[多实例集群](16-cluster.md)） | 应用层 HTTP / WS / 后台任务 / 有状态房间的水平扩缩容 | Gossip 视图 + 一致性哈希 + 外部共享 SQL / Redis 持久化 |
| `StateMachinePlugin`（[持久化状态机](26-state-machine.md)） | 订单、审批流等单实体的状态流转与幂等重放 | 依赖共享 SQL 乐观锁 CAS（支持业务表同事务）或 Redis 脚本 |

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 切到 `mode = "cluster"` 启动报配置错误 | 漏配了必填的 `consensus.listen_addr`、`consensus.data_dir` 或合法 `node_id`（须 `>= 1`） | 按上方 3 节点示例为每个节点补齐独立端口、唯一 ID 与 WAL 数据目录 |
| 写接口返回 `503` `consensus_no_quorum` | 在线节点少于多数派（3 节点至少需 2 台存活）或尚未选出 Leader | 检查 `consensus status` 确认对端 `listen_addr` 网络连通与各节点 `psk` 一致 |
| 请求返回 `504` `consensus_timeout` / `consensus_leadership_lost` | 提案发出期间网络超时或发生切主，写入结局未知 | 结合客户端幂等键重查状态或携带相同 `(client_id, request_seq)` 安全重试 |

## 参考

- [共识插件参考](../../crates/plugins/docs/CONSENSUS.md)：四大正交抽象（`ConsensusEngine`、`ConsensusTransport`、`LogStore`、`StateMachine`）与完整配置键表
- [consensus-ledger 示例](../../examples/consensus-ledger/README.md)：基于 `ConsensusPlugin` 构建的 3 节点分布式复式账本与集成测试
