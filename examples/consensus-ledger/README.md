# consensus-ledger

> [kxed](https://crates.io/crates/kxed) 共识账本示例工程（[官网](https://kxed.dev) | [源码](https://github.com/StringKe/kxed)）。

基于 `kxed-plugin-consensus` 构建的分布式复式账本服务示例，演示如何在 `kxed` 上实现确定性复制状态机、批量原子转账、线性一致读、Leader 切主容错与 WAL 快照恢复。

## 核心看点

- **确定性状态机（`LedgerStateMachine`）**：实现 `kxed::plugins::consensus::StateMachine`，支持开户（`CreateAccount`）、批量转账（`CreateTransfers`）、线性一致读（`LookupAccount`）以及 `postcard` 快照压缩与安装。
- **批量原子转账**：`atomic = true`（默认）时整批预演校验，任一笔余额不足、账户不存在、账簿不匹配或转账 ID 重复均整批拒绝且零状态变更；`atomic = false` 时按顺序逐条结算并返回每条确定性结果。
- **零外部依赖持久化与复制**：配置 `consensus.data_dir` 即自动启用顺序追加的 `FileWalLogStore`，切换到 `consensus.mode = "cluster"` 即启用 3 节点 Raft 集群与独立私网 TCP 复制。

## 接口清单

| 接口 | 说明 |
| --- | --- |
| `POST /accounts` | 创建账户（支持 `ledger`、`initial_balance`、`allow_overdraft` 与可选幂等键 `client_id` / `request_seq`） |
| `POST /transfers` | 批量转账（默认 `atomic = true` 整批原子提交；余额不足返回 `422 Unprocessable Entity`） |
| `GET /accounts/{id}` | 线性一致读账户借贷累计与实时余额（集群模式下经 ReadIndex 确认多数派） |
| `GET /status` | 查询当前节点的 Raft 角色、任期、Leader 与日志提交进度 |
| `POST /snapshot` | 主动触发快照落盘与前缀日志清理 |

## 单机运行

在仓库根目录零配置启动（默认 `Standalone` 模式，监听 `127.0.0.1:8080`）：

```bash
cargo run --locked -p kxed-example-consensus-ledger
```

如需单机落盘 WAL，设置 `KXED__CONSENSUS__DATA_DIR`：

```bash
KXED__CONSENSUS__DATA_DIR=/tmp/kxed-ledger-standalone \
  cargo run --locked -p kxed-example-consensus-ledger
```

另开终端验证开户、批量原子转账、余额不足整批拒绝与线性一致查询：

```bash
# 1. 创建账户 1（初始余额 1000）与账户 2（初始余额 0）
curl --fail -X POST http://127.0.0.1:8080/accounts \
  -H 'content-type: application/json' \
  -d '{"id":1,"ledger":1,"initial_balance":1000}'

curl --fail -X POST http://127.0.0.1:8080/accounts \
  -H 'content-type: application/json' \
  -d '{"id":2,"ledger":1,"initial_balance":0}'

# 2. 批量原子转账（两笔合计 350）
curl --fail -X POST http://127.0.0.1:8080/transfers \
  -H 'content-type: application/json' \
  -d '{"atomic":true,"transfers":[{"id":101,"debit_account_id":1,"credit_account_id":2,"ledger":1,"amount":200},{"id":102,"debit_account_id":1,"credit_account_id":2,"ledger":1,"amount":150}]}'

# 3. 余额不足批次整批拒绝（第一笔 100 合法，第二笔 900 超出余额，整批回滚返回 422）
curl -i -X POST http://127.0.0.1:8080/transfers \
  -H 'content-type: application/json' \
  -d '{"atomic":true,"transfers":[{"id":103,"debit_account_id":1,"credit_account_id":2,"ledger":1,"amount":100},{"id":104,"debit_account_id":1,"credit_account_id":2,"ledger":1,"amount":900}]}'

# 4. 线性一致读余额（账户 1 为 650，账户 2 为 350）
curl --fail http://127.0.0.1:8080/accounts/1
curl --fail http://127.0.0.1:8080/accounts/2
```

## 3 节点集群配置

本机运行 3 节点 Raft 集群时，为每个节点准备一份独立配置文件（例如 `node1.toml`、`node2.toml`、`node3.toml`），分别指定不同的 `server.http.bind`、`consensus.node_id`、`consensus.listen_addr` 与 `consensus.data_dir`：

```toml
# node1.toml（node2 / node3 对应替换端口、node_id、data_dir 与 peers）
[server.http]
bind = "127.0.0.1:18081"

[consensus]
mode = "cluster"
node_id = 1
listen_addr = "127.0.0.1:19101"
data_dir = "/tmp/kxed-ledger-node1"
psk = "ledger-cluster-shared-secret"
snapshot_threshold = 1000

[[consensus.peers]]
id = 2
addr = "127.0.0.1:19102"

[[consensus.peers]]
id = 3
addr = "127.0.0.1:19103"
```

在三个终端分别指向各自配置目录启动同一份二进制即可组网选主；向任意 Follower 节点发起写请求默认会透明转发给当前 Leader 执行（仅在集群无 Leader 或转发失败时返回 `503 Service Unavailable`），向任意节点发起 `GET /accounts/{id}` 均提供线性一致读。

## 运维命令

注册 `ConsensusPlugin<LedgerStateMachine>` 后，应用二进制自带 `consensus status` 子命令，可查看节点 ID、运行模式、角色、任期、Leader、commit/applied 进度与成员列表：

```bash
cargo run --locked -p kxed-example-consensus-ledger -- consensus status --json
```

## 集成测试

运行端到端 3 节点集群测试（覆盖批量原子转账、线性一致读、Leader 宕机自动切主不丢账、Follower 重启追日志与快照恢复）：

```bash
cargo test --locked -p kxed-example-consensus-ledger
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [Cargo.toml](Cargo.toml) | 开启 `kxed` 的 `consensus` feature |
| [src/ledger/mod.rs](src/ledger/mod.rs) | 确定性双边账本 `LedgerStateMachine`、批量原子转账与快照编解码 |
| [src/lib.rs](src/lib.rs) | `ConsensusPlugin<LedgerStateMachine>` 装配与 HTTP 路由处理器 |
| [src/main.rs](src/main.rs) | 服务启动入口 |
| [tests/cluster_ledger.rs](tests/cluster_ledger.rs) | 3 节点真实 TCP + WAL 集群端到端集成测试 |
