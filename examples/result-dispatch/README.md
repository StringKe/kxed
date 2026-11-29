# result-dispatch

围绕商品实时报价场景，演示用 `#[dispatch]` 将计算请求从无执行资格的网关节点派发给集群 worker 节点同步执行，并按失败分类自动退避重发或原样还原业务错误枚举。

## 核心看点

- `#[dispatch]` 函数在单实例下直接本机执行，多实例集群下经 Fabric 负载均衡路由至具备执行资格的 worker 节点，协议合同见 [SPEC 第 7.8 节](../../docs/SPEC.md#78-result-dispatch)。
- `#[derive(CallFailure)]` 为 `QuoteError` 统一声明业务错误码、HTTP 状态码与失败分类，跨进程 CBOR 传输后仍精确还原为原始 Rust 枚举变体。
- `CallRetry::new(3).backoff(100ms).idempotent()` 智能区分重试边界：节点缺席（`not_executed`）与幂等调用超时（`indeterminate`）自动退避重发；未知商品、非法数量等确定性业务错误（`settled`）单次直返，绝不盲目重试。

```mermaid
flowchart LR
    client["HTTP 客户端"] --> gw["网关进程 :8080<br/>tasks.execution.enabled = false"]
    gw -->|"#[dispatch] CBOR + CallRetry"| wk["Worker 进程 :8081<br/>执行 quote 计算"]
    wk -->|"Result<Quote, QuoteError>"| gw
```

1. 跨进程派发函数声明：

<!-- 不编译：摘自 src/pricing.rs，函数体省略，完整代码由 examples 门禁编译 -->
```rust,ignore
#[dispatch]
pub(crate) async fn quote(_ctx: &AppCtx, sku: String, quantity: u32) -> Result<Quote, QuoteError> {
    // 查价目表，数量超限返回 InvalidQuantity，未知商品返回 UnknownSku
}
```

2. 业务与传输错误统一定义：

<!-- 不编译：摘自 src/error.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, CallFailure)]
pub(crate) enum QuoteError {
    #[call_failure(code = "unknown_sku", status = 404, message = "sku {0} is not in the catalog")]
    UnknownSku(String),
    #[call_failure(code = "invalid_quantity", status = 422, message = "quantity must be between 1 and {max}")]
    InvalidQuantity { max: u32 },
    #[call_failure(transparent, from)]
    Dispatch(DispatchError),
}
```

## 本地运行

单实例快速试跑时，直接启动即可（监听 `127.0.0.1:8080`，`executed_by` 与 `gateway_pid` 相同）：

```bash
cargo run --locked -p kxed-example-result-dispatch
```

验证「网关 + Worker」双进程分离拓扑时，先执行 `cargo build --locked -p kxed-example-result-dispatch`，在终端一启动关闭执行资格的纯网关进程（HTTP `8080`，经本机加密组播自动发现）：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
KXED__TASKS__EXECUTION__ENABLED=false \
  ./target/debug/kxed-example-result-dispatch
```

在终端二启动具备执行资格的 worker 进程（HTTP `8081`）：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__DISCOVERY__MODE=multicast \
KXED__FABRIC__PLACEMENT__EXPECTED_NODES=2 \
  ./target/debug/kxed-example-result-dispatch
```

## 验证请求

若在终端二启动前请求网关，网关退避重试 3 次后返回 503 `dispatch_no_executor`（`"retry":"not_executed","attempts":3`）。双节点就绪后请求网关，验证跨节点正常报价与两类不重发的业务错误：

```bash
curl --fail http://127.0.0.1:8080/quotes/apple/3; echo
curl --silent http://127.0.0.1:8080/quotes/durian/1; echo
curl --silent http://127.0.0.1:8080/quotes/apple/0; echo
```

预期第一条返回报价且 `executed_by` 为 worker 的 PID；后两条分别返回 404 `unknown_sku` 与 422 `invalid_quantity`，`attempts` 均为 `1`。运行单测与真实双进程集成测试：

```bash
cargo test --locked -p kxed-example-result-dispatch
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs) | 网关路由 `/quotes/{sku}/{quantity}`、`QUOTE_RETRY` 策略与响应组装 |
| [src/pricing.rs](src/pricing.rs) | `#[dispatch]` 标注的 `quote` 函数与记录执行节点 PID 的 `Quote` 结构体 |
| [src/error.rs](src/error.rs) | 基于 `#[derive(CallFailure)]` 的 `QuoteError` 枚举定义 |
| [src/tests.rs](src/tests.rs)、[tests/cluster.rs](tests/cluster.rs) | 错误分类单测，以及真实双进程跨节点调用、直返错误与缺席退避测试 |
