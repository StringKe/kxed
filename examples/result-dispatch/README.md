# 把报价请求交给计算节点

先在单进程内比较进程号，再启动独立的网关和计算节点，对比成功报价、业务错误和节点不可用的响应。

## 启动

单进程运行时，`executed_by` 和 `gateway_pid` 应相同。

```bash
cargo run --locked -p kxed-example-result-dispatch
```

验证双进程时，先停止单进程服务。执行 `cargo build --locked -p kxed-example-result-dispatch`，再启动只接收请求的网关。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__EXECUTION__ENABLED=false \
  ./target/debug/kxed-example-result-dispatch
```

在终端二启动具备执行资格的 worker 进程（HTTP `8081`）。

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-result-dispatch
```

## 验证

只启动网关时，首个请求会尝试 3 次，再返回 503 `dispatch_no_executor`。两个进程就绪后重复请求。

```bash
curl --fail http://127.0.0.1:8080/quotes/apple/3; echo
curl --silent http://127.0.0.1:8080/quotes/durian/1; echo
curl --silent http://127.0.0.1:8080/quotes/apple/0; echo
```

第一条返回报价，`executed_by` 是计算进程 PID。其余两条分别返回 404 `unknown_sku` 和 422 `invalid_quantity`，`attempts` 均为 1。

```bash
cargo test --locked -p kxed-example-result-dispatch
```

## 源码

[src/main.rs](src/main.rs) · [src/pricing.rs](src/pricing.rs) · [src/error.rs](src/error.rs) · [src/tests.rs](src/tests.rs) · [tests/cluster.rs](tests/cluster.rs)
