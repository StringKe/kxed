# 共识与复制状态机

用 `KvStateMachine` 写入并读取一个键值。单机验证后，可用三节点示例检查 Raft 复制。

## 编写键值写入与读取接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-consensus"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["consensus"] }
```

新建 `src/main.rs`，注册 `ConsensusPlugin::new(KvStateMachine::new())` 并通过 `ConsensusHandle` 读写。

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

默认使用 `standalone`，以下验证只启动一个实例。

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

预期输出如下。

```text output
stored
tokyo
```

## 3 节点 Raft 集群配置

每个节点分配独立的 `node_id`、`listen_addr`、`data_dir`、`server.http.bind`，`peers` 指向其余节点。将占位密钥替换为三台机器共享的随机值。

节点 1 的配置示例。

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

运行 `./app consensus status --json` 确认选主和日志进度。重启与切主验证见[共识账本](../../examples/consensus-ledger/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 切到 `mode = "cluster"` 启动报配置错误 | 漏配了必填的 `consensus.listen_addr`、`consensus.data_dir` 或合法 `node_id`（须 `>= 1`） | 按上方 3 节点示例为每个节点补齐独立端口、唯一 ID 与 WAL 数据目录 |
| 写接口返回 `503` `consensus_no_quorum` | 在线节点少于多数派（3 节点至少需 2 台存活）或尚未选出 Leader | 检查 `consensus status` 确认对端 `listen_addr` 网络连通与各节点 `psk` 一致 |
| 请求返回 `504` `consensus_timeout` / `consensus_leadership_lost` | 提案发出期间网络超时或发生切主，写入结局未知 | 结合客户端幂等键重查状态或携带相同 `(client_id, request_seq)` 安全重试 |

继续阅读 [共识插件参考](../../crates/plugins/docs/CONSENSUS.md)、[consensus-ledger 示例](../../examples/consensus-ledger/README.md)。
