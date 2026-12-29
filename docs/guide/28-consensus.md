# 共识与复制状态机

用 `KvStateMachine` 写入并读取一个键值。单机验证后，可用三节点示例检查 Raft 复制。

## 编写键值写入与读取接口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-consensus"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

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

默认使用 `standalone`，状态和日志保存在当前进程的内存里。`propose` 提交一条写命令，`read` 用同一个句柄读取。切换到集群时，两条接口不需要更改调用方式。

## 验证

启动一个新进程，让 `city` 从空状态开始。

```bash run
cargo run
```

先读一个尚未赋值的键，再写入并执行线性一致读取。

```bash exec
curl --fail --silent http://127.0.0.1:8080/kv/city
curl --fail --silent -X POST http://127.0.0.1:8080/kv/city/tokyo
curl --fail --silent http://127.0.0.1:8080/kv/city
```

预期输出如下。

```text output
missing
stored
tokyo
```

第一次读取返回的是正文 `missing`，HTTP 请求本身仍然成功。这个示例用同一个字符串表示「键不存在」和「内容无法解码为 UTF-8」。业务中如果允许存储字面值 `missing`，应改用明确的缺失状态或结构化响应。

写入 `tokyo` 后再读到它，说明单机的命令提交和查询都能工作。再执行一遍命令时，第一行会变成 `tokyo`。重启默认内存后端后，第一行又会变成 `missing`。单机恢复测试可以设置独立的 `consensus.data_dir`，重启后用原目录读取。

## 3 节点 Raft 集群配置

下面演示在同一台机器上启动三个进程。每个进程要有自己的 `node_id`、复制监听地址 `listen_addr`、日志目录 `data_dir` 和 HTTP 端口。客户端访问 HTTP 端口，`peers` 只填写另外两个节点的复制地址，不能填自己的地址。

下面是节点 1。其余节点按同样规则改写。跨机器部署时，把回环地址换成彼此可达的私网地址。移除占位密钥，在各进程通过 `KXED__CONSENSUS__PSK` 注入同一份随机密钥。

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

### 确认选主和读写

本章的服务只挂载了读写路由。要观察运行中的节点，可以在应用内调用 `ConsensusHandle::status()`，或按[共识账本示例](../../examples/consensus-ledger/README.md)逐台读取 `/status`。该示例另有自己的转账接口。

1. 先确认各节点报告相同的 `leader_id`，再提交写入。Follower 知道 Leader 时会转发写入。观察各节点的 `last_applied` 是否追上提交进度。
2. 在另一节点调用 `read`。集群通过 ReadIndex 确认进度后读取。允许读到旧值的场景才选择 `local_read`。
3. 在隔离的测试集群中停一个节点，剩余两个节点应能在选主完成后继续写入。再失去一个节点时，单个节点无法确认新提案。恢复多数派后先读回状态，再决定是否重试。

`./app consensus status --json` 会在独立进程中[打开配置指定的日志和监听地址](../../crates/plugins/src/consensus/plugin/mod.rs)。先停止占用同一份资源的服务。该命令报告自身进程的状态，无法直接观察另一个运行中的节点。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 切到 `mode = "cluster"` 启动报配置错误 | 漏配了必填的 `consensus.listen_addr`、`consensus.data_dir`、`consensus.psk`，或 `node_id` 小于 1 | 按上方 3 节点示例为每个节点补齐独立端口、唯一 ID 与 WAL 数据目录，各节点填同一个 `psk` |
| 写接口返回 `503` `consensus_no_quorum` | 在线节点少于多数派（3 节点至少需 2 台存活）或尚未选出 Leader | 检查 `consensus status` 确认对端 `listen_addr` 网络连通与各节点 `psk` 一致 |
| 请求返回 504 `consensus_timeout` 或 `consensus_leadership_lost` | 超时或切主时，写入结果可能还未确认 | 恢复后读回业务状态。对不能重复执行的动作，改用下述带请求标识的写入 |

本例的 `propose` 没有传入幂等标识。重复设置相同值会掩盖重复提交，而且可能覆盖后续写入。需要识别重试时，首次提交就用 [`propose_idempotent`](../../crates/plugins/docs/CONSENSUS.md#快速接入)，持久保存 `client_id`、`request_seq` 和原命令。重试时三者保持不变，长期去重仍由业务存储负责。

继续阅读 [共识插件参考](../../crates/plugins/docs/CONSENSUS.md)、[consensus-ledger 示例](../../examples/consensus-ledger/README.md)。
