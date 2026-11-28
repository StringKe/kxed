# 共识与复制状态机

本篇用 `ConsensusPlugin` 挂载内置 `KvStateMachine`，实现单机直通写入、线性一致读与集群配置切换。

## 编写键值写入与读取接口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](02-http.md)。

第 1 步，新建 `Cargo.toml`，启用 `consensus` 特性：

```toml
[package]
name = "guide-consensus"
version = "0.0.1-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.1-alpha", features = ["consensus"] }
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

## 切换到多节点 Raft 集群

不改业务代码，在各节点的 `config/consensus.toml` 中设置 `mode = "cluster"`、`node_id`、`listen_addr`、`data_dir`、`psk` 与 `peers` 即可组网选主：

- Follower 收到的 `propose` 写请求会自动透明转发给当前 Leader 执行。
- `read` 在集群模式下经 ReadIndex 确认多数派后读取状态机，保证线性一致性；完整 3 节点 WAL + TCP 复式账本集群示例见 [`examples/consensus-ledger`](../../examples/consensus-ledger/README.md)。

## 参考

- [共识插件参考](../../crates/plugins/docs/CONSENSUS.md)：四大正交抽象（`ConsensusEngine`、`ConsensusTransport`、`LogStore`、`StateMachine`）与完整配置键表
- [consensus-ledger 示例](../../examples/consensus-ledger/README.md)：基于 `ConsensusPlugin` 构建的分布式复式账本与 3 节点集成测试
