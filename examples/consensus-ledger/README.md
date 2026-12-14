# 验证批量转账的原子性

转账两笔共 350，再提交一批余额不足的转账。核对两个账户的余额，确认失败批次没有扣款。

## 单机运行

在仓库根目录启动单节点，默认监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-consensus-ledger
```

需要持久化 WAL 时，改用以下启动命令。

```bash
KXED__CONSENSUS__DATA_DIR=/tmp/kxed-ledger-standalone \
  cargo run --locked -p kxed-example-consensus-ledger
```

## 验证转账

在另一个终端创建账户并提交两批转账。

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

第二批应返回 422，余额仍为 650 和 350。

## 接口清单

| 接口 | 说明 |
| --- | --- |
| `POST /accounts` | 创建账户（支持 `ledger`、`initial_balance`、`allow_overdraft` 与可选幂等键 `client_id` / `request_seq`） |
| `POST /transfers` | 批量转账（默认 `atomic = true` 整批原子提交。余额不足返回 `422 Unprocessable Entity`） |
| `GET /accounts/{id}` | 线性一致读账户借贷累计与实时余额（集群模式下经 ReadIndex 确认多数派） |
| `GET /status` | 查询当前节点的 Raft 角色、任期、Leader 与日志提交进度 |
| `POST /snapshot` | 主动触发快照落盘与前缀日志清理 |

## 3 节点集群配置

为每个节点准备独立配置目录。节点 ID、HTTP 端口、复制端口和数据目录不能重复。每个节点的 `peers` 只列另外两个节点，三个节点共用一把密钥。

```toml
# 节点 1 的配置，仅限本机演示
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

在三个终端分别加载各自配置。Follower 将写入转发给 Leader，无 Leader 或转发失败时返回 503。读取可请求任意节点。

## 运维命令

查看节点 ID、角色、任期和复制进度。

```bash
cargo run --locked -p kxed-example-consensus-ledger -- consensus status --json
```

## 集成测试

测试覆盖转账、切主、日志追赶与快照恢复。

```bash
cargo test --locked -p kxed-example-consensus-ledger
```

## 源码

[Cargo.toml](Cargo.toml) · [src/ledger/mod.rs](src/ledger/mod.rs) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [tests/cluster_ledger.rs](tests/cluster_ledger.rs)
