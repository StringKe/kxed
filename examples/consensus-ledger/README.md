# 验证批量转账的原子性

转账两笔共 350，再提交一批余额不足的转账。核对两个账户的余额，确认失败批次没有扣款。

做法见[复式账本教程](../../docs/guide/27-ledger.md)和 [Raft 共识教程](../../docs/guide/28-consensus.md)，接口与规则见[复式账本手册](../../crates/plugins/docs/LEDGER.md)和[共识手册](../../crates/plugins/docs/CONSENSUS.md)。

## 单机运行

在仓库根目录启动单节点，默认监听 `127.0.0.1:8080`。

```bash
cargo run --locked -p kxed-example-consensus-ledger
```

默认单节点状态保存在内存里。若要演练 WAL 恢复，停止原服务，准备一个空目录。重启时复用这个目录并直接查余额。

```bash
ledger_dir="$(mktemp -d)"
KXED__CONSENSUS__DATA_DIR="$ledger_dir" \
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

首批响应应为 `status = committed` 且 `applied = 2`。第二批返回 422，`failed_index = 1`、`transfer_id = 104`、`reason = insufficient_funds`，余额仍为 650 和 350。下标从 0 开始。若把第二批改为 `atomic = false` 再提交，第一笔能单独结算，余额将变为 550 和 450。此时应检查 `outcomes` 的每一项。

账户编号必须非零。重复开户返回 409，重复转账 ID、零金额、双方相同或账本不匹配都会触发转账校验。开户和批量转账都支持幂等请求。只有同时提供 `client_id` 和 `request_seq` 才会启用去重。同一次请求重试时保留这两个值，新请求使用新的序号。

## 接口清单

| 接口 | 说明 |
| --- | --- |
| `POST /accounts` | 创建账户（支持 `ledger`、`initial_balance`、`allow_overdraft` 与可选幂等键 `client_id` / `request_seq`） |
| `POST /transfers` | 批量转账（默认 `atomic = true` 整批原子提交。余额不足返回 `422 Unprocessable Entity`） |
| `GET /accounts/{id}` | 线性一致读账户借贷累计与实时余额（集群模式下经 ReadIndex 确认多数派） |
| `GET /status` | 查询当前节点的 Raft 角色、任期、Leader 与日志提交进度 |
| `POST /snapshot` | 主动触发快照落盘与前缀日志清理 |

## 3 节点集群配置

在本机创建三个独立目录，分别写入 HTTP 和共识配置。`KXED_CONFIG_DIR` 下的文件名已经对应配置段，服务文件里写 `[http]`，共识文件里直接写 `node_id` 和 `[[peers]]`。节点 ID、监听端口和数据目录都要独立。每个节点的 `peers` 只列另外两个节点。

下面的命令在同一终端执行。先编译程序，生成一份临时共享密钥。三个节点共用该密钥。确保本机 HTTP 端口 18081 到 18083 以及复制端口 19101 到 19103 空闲。

```bash
cargo build --locked -p kxed-example-consensus-ledger
cluster="$(mktemp -d)"
export KXED__CONSENSUS__PSK="$(openssl rand -hex 32)"
for node in 1 2 3; do
  dir="$cluster/node$node"
  mkdir -p "$dir/config" "$dir/data"
  printf '[http]\nbind = "127.0.0.1:1808%s"\n' "$node" > "$dir/config/server.toml"
  {
    printf 'mode = "cluster"\nnode_id = %s\n' "$node"
    printf 'listen_addr = "127.0.0.1:1910%s"\n' "$node"
    printf 'data_dir = "%s/data"\nsnapshot_threshold = 1000\n' "$dir"
    for peer in 1 2 3; do
      if [ "$peer" != "$node" ]; then
        printf '[[peers]]\nid = %s\naddr = "127.0.0.1:1910%s"\n' "$peer" "$peer"
      fi
    done
  } > "$dir/config/consensus.toml"
done
```

启动三个节点并分别查询状态，等选出 Leader 再把上面转账请求的 HTTP 端口改为其中一个节点的端口。

```bash
KXED_CONFIG_DIR="$cluster/node1/config" ./target/debug/kxed-example-consensus-ledger &
node_a=$!
KXED_CONFIG_DIR="$cluster/node2/config" ./target/debug/kxed-example-consensus-ledger &
node_b=$!
KXED_CONFIG_DIR="$cluster/node3/config" ./target/debug/kxed-example-consensus-ledger &
node_c=$!
```

```bash
for port in 18081 18082 18083; do
  curl --fail "http://127.0.0.1:$port/status"; echo
done
```

Follower 将写入转发给 Leader，无 Leader 或转发失败时返回 503。读取可请求任意节点。若无法完成选举，逐项核对共享密钥、复制端口和对端名单。结束后在原终端执行 `kill "$node_a" "$node_b" "$node_c"` 并清除 `KXED__CONSENSUS__PSK`。

## 运维命令

运行中的节点用 `GET /status` 查看节点 ID、角色、任期和复制进度。`POST /snapshot` 返回 `last_included_index`，可与状态中的快照进度核对。以下命令在独立进程中加载配置。若配置了持久化目录或集群监听地址，先停止占用这些资源的服务。

```bash
cargo run --locked -p kxed-example-consensus-ledger -- consensus status --json
```

## 集成测试

测试覆盖转账、切主、日志追赶与快照恢复。

```bash
cargo test --locked -p kxed-example-consensus-ledger
```

## 源码

[Cargo.toml](Cargo.toml) · [src/ledger/mod.rs](src/ledger/mod.rs) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [tests/cluster_ledger.rs](tests/cluster_ledger.rs) · [tests/cluster_ledger_recovery.rs](tests/cluster_ledger_recovery.rs)
