# 把报价请求交给计算节点

先在单进程内比较进程号，再启动独立的网关和计算节点，对比成功报价、业务错误和节点不可用的响应。

写法见[分发计算教程](../../docs/guide/15-dispatch.md)。

## 启动

在仓库根目录启动单进程服务，运行下方报价请求。单进程时，`quote.executed_by` 和 `gateway_pid` 应相同。

```bash
cargo run --locked -p kxed-example-result-dispatch
```

验证双进程时，先停止单进程服务。执行 `cargo build --locked -p kxed-example-result-dispatch`，再启动只接收请求的网关。下面按[双进程测试](tests/cluster.rs)的方式用固定本机地址发现节点，需空出 HTTP 端口 8080、8081 和 gossip 端口 19181、19182。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:0 \
KXED__FABRIC__GOSSIP__BIND=127.0.0.1:19181 \
KXED__FABRIC__SEEDS=127.0.0.1:19182 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__EXECUTION__ENABLED=false \
  ./target/debug/kxed-example-result-dispatch
```

先从另一终端运行 `curl -i http://127.0.0.1:8080/quotes/apple/3`。只有网关时，预期 HTTP 503，错误码 `dispatch_no_executor`，重试分类 `not_executed`，尝试次数 3。

再启动具备执行资格的计算进程，监听 8081。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:0 \
KXED__FABRIC__GOSSIP__BIND=127.0.0.1:19182 \
KXED__FABRIC__SEEDS=127.0.0.1:19181 \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-result-dispatch
```

## 验证

等待两个进程完成发现后请求网关。若仍然返回 503，检查种子地址是否指向对端、计算进程是否继承了禁用执行的环境变量。组播与存储发现的其他配置见 [Fabric](../../crates/runtime/docs/FABRIC.md)。

```bash
curl --fail http://127.0.0.1:8080/quotes/apple/3; echo
curl --silent -i http://127.0.0.1:8080/quotes/durian/1; echo
curl --silent -i http://127.0.0.1:8080/quotes/apple/0; echo
```

- 苹果单价 120 分，`quote.total_cents` 应为 360。双进程模式下 `quote.executed_by` 是计算进程 PID，与 `gateway_pid` 不同。
- 价目表只含 `apple`、`pear` 和 `melon`，数量限 1 到 1000。后两条分别返回 404 `unknown_sku` 和 422 `invalid_quantity`，`retry` 为 `settled`，`attempts` 均为 1。
- 停止计算进程，等网关发现其离线，再次请求苹果报价应恢复为 503。重启计算进程，完成发现后应恢复报价。

[重试策略](src/main.rs)最多尝试 3 次，初始退避 100 毫秒。报价仅读取价目表，可以在超时导致结果未知时重试。写入业务数据的请求需先保证重复执行不会产生额外副作用。

```bash
cargo test --locked -p kxed-example-result-dispatch
```

## 源码

[src/main.rs](src/main.rs) · [src/pricing.rs](src/pricing.rs) · [src/error.rs](src/error.rs) · [src/tests.rs](src/tests.rs) · [tests/cluster.rs](tests/cluster.rs)
