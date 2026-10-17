# result-dispatch

`#[dispatch]` 把一次函数调用交给集群里有执行资格的进程，调用方等待并取回 typed 结果。本示例用报价计算演示：网关进程收 HTTP 请求，报价在 worker 进程执行，结果或错误回到网关。

## 为什么用 Result dispatch

有些计算要立即拿到结果，又不应该占用接入进程，例如报价、风控评分、图片尺寸计算。这类调用适合 Result dispatch：

| 需求 | 选择 |
| --- | --- |
| 等一次函数结果，失败要知道原因 | Result dispatch |
| 后台执行，要能查询、取消、重试、持久化 | Task |
| 只通知，不等结果 | Event |
| 同一实体的状态只在一个进程里修改 | Resident |

同一份代码在单进程下直接在本机执行，在多进程下由框架按负载选执行进程。业务代码里没有节点身份。

## 分步说明

### 1. 声明函数

`src/pricing.rs` 里的 `quote` 标注 `#[dispatch]`。首参是上下文 `&AppCtx`：调用方写 `quote(&ctx, sku, quantity)`，用自己的上下文选路；函数体内它是执行进程的上下文，不带调用方的请求身份。其余参数和返回值按业务载荷编码（CBOR，按字段名）传输，所以类型要实现 `Serialize` 与 `Deserialize`：

<!-- 不编译：摘自 src/pricing.rs，函数体省略，完整代码由 examples 门禁编译 -->
```rust,ignore
#[dispatch]
pub(crate) async fn quote(_ctx: &AppCtx, sku: String, quantity: u32) -> Result<Quote, QuoteError> {
    // 查价目表，数量超限返回 InvalidQuantity，未知商品返回 UnknownSku
}
```

`Quote::executed_by` 记录执行进程的 pid，用来观察调用在哪个进程执行。

### 2. 定义错误类型

返回值必须是 `Result<T, E>`，`E` 还要实现 `From<DispatchError>`。错误有两个来源：

- 业务错误：函数自己返回的 `Err(E)`，由执行进程原样送回，调用方拿到的是同一个枚举值，不会变成字符串。
- 框架错误：选路、传输、超时这类失败，框架产生 `DispatchError`，再经 `From<DispatchError>` 转成 `E`。`E = AppErr` 时直接得到带 code 的 HTTP 错误，`DispatchError` 的分类与 `may_have_executed()` 随之保留，例如 `dispatch_panic` 仍是 `Indeterminate`。

`src/error.rs` 的 `QuoteError` 用 `UnknownSku`、`InvalidQuantity` 表示业务错误，用 `Dispatch(DispatchError)` 保存框架错误，code、分类、状态码与文案都由 `#[derive(CallFailure)]` 按变体声明：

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

业务变体的 `class` 缺省为 `settled`，`may_have_executed()` 为真，因为函数执行后才会返回它们；执行前就拒绝的变体写 `executed = false`，可重发的写 `class = not_executed`。`transparent` 把 code、分类、状态码与文案交给 `DispatchError`，`from` 同时生成 `From<DispatchError>`。

写了 `status` 的枚举另得到 `From<QuoteError> for AppErr`：状态码取变体声明的值，`transparent` 变体用 `DispatchError` 自己的转换，`class()` 与 `may_have_executed()` 都保留，handler 返回 `AppErr` 时直接 `?`。写了 `message` 的枚举另得到 `Display` 与 `std::error::Error`，文案里的 `{max}` 取命名字段，`{0}` 取元组字段。

### 3. 按分类重发

`CallFailure::class()` 返回三种 `FailureClass`：

| 分类 | 含义 | `CallRetry` 的处理 |
| --- | --- | --- |
| `not_executed` | 函数确定没有执行 | 退避后重发 |
| `indeterminate` | 函数可能已执行，结果未知 | 只在声明了 `.idempotent()` 时重发 |
| `settled` | 结局已定，重发得到同样结果 | 不重发 |

| `DispatchError` | code | HTTP 状态 | 分类 |
| --- | --- | --- | --- |
| `Unavailable` | `dispatch_unavailable` | 503 | `not_executed`（选中的执行进程繁忙、关闭、失联，或请求信封解不开、函数名或信封版本不符被拒收；集群未达 `fabric.placement.expected_nodes` 时也是它） |
| `NoExecutor` | `dispatch_no_executor` | 503 | `not_executed`（此刻没有接纳新工作的执行进程，例如 worker 尚未加入、全部离开或在 drain；worker 加入后重发即可成功） |
| `Timeout` | `dispatch_timeout` | 504 | `indeterminate` |
| `Interrupted` | `dispatch_interrupted` | 502 | `indeterminate` |
| `ReplyUndeliverable` | `dispatch_reply_undeliverable` | 502 | `indeterminate`（已执行，应答超过 64 KiB 帧上限） |
| `ReplyUndecodable` | `dispatch_reply_undecodable` | 502 | `indeterminate`（已执行，应答解不开，通常是两端返回类型不兼容） |
| `ReplyEncode` | `dispatch_reply_encode_failed` | 500 | `indeterminate`（已执行，应答无法编码） |
| `Panic`、`Failed` | `dispatch_panic`、`dispatch_failed` | 500 | `indeterminate` |
| `TooLarge` | `dispatch_too_large` | 413 | `settled`（参数超过帧上限） |
| `Encode`、`Decode` | `dispatch_encode_failed`、`dispatch_decode_failed` | 500 | `settled`（参数无法编码或执行侧解不开） |
| `NotRegistered` | `dispatch_not_registered` | 500 | `settled` |

`src/main.rs` 的 `QUOTE_RETRY` 是 `CallRetry::new(3).backoff(100ms).idempotent()`：最多 3 次，第 n 次失败后等 n × 100 ms。`quote` 只读价目表，是幂等调用，所以超时和中断也重发。有副作用的函数不写 `.idempotent()`，结果未知时不重发，改为查询业务状态确认结果。

### 4. 返回 HTTP 响应

失败时网关返回 JSON：`error` 是 code，`retry` 是上表的分类，`attempts` 是实际调用次数。HTTP 状态码取 `AppErr::from(error).status()`：`unknown_sku` 为 404，`invalid_quantity` 为 422，框架错误按上表。

## 运行

单进程，报价在本机执行：

```bash
cargo run --locked -p kxed-example-result-dispatch
curl http://127.0.0.1:8080/quotes/apple/3
```

预期输出，`executed_by` 与 `gateway_pid` 相同：

```json
{"quote":{"sku":"apple","quantity":3,"total_cents":360,"executed_by":51728},"gateway_pid":51728,"attempts":1}
```

两个进程：先 `cargo build --locked -p kxed-example-result-dispatch`，再在仓库根目录开两个终端。网关设 `KXED__TASKS__EXECUTION__ENABLED=false`，不参与执行，报价只能交给 worker。

网关：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8080 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7900 \
KXED__FABRIC__SEEDS=127.0.0.1:7911 \
KXED__FABRIC__PLACEMENT__QUORUM=2 \
KXED__TASKS__EXECUTION__ENABLED=false \
  ./target/debug/kxed-example-result-dispatch
```

worker 没起来时请求网关：

```bash
curl http://127.0.0.1:8080/quotes/apple/3
```

```json
{"error":"dispatch_no_executor","message":"no process accepts dispatch work","retry":"not_executed","attempts":3}
```

网关自己不执行，集群里没有执行进程，调用确定没有执行；`QUOTE_RETRY` 按 `not_executed` 退避重发到 3 次上限后返回 503。

worker：

```bash
KXED__SERVER__HTTP__BIND=127.0.0.1:8081 \
KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7910 \
KXED__FABRIC__SEEDS=127.0.0.1:7901 \
KXED__FABRIC__PLACEMENT__QUORUM=2 \
  ./target/debug/kxed-example-result-dispatch
```

再请求网关，`executed_by` 是 worker 的 pid：

```bash
curl http://127.0.0.1:8080/quotes/apple/3
curl http://127.0.0.1:8080/quotes/durian/1
curl http://127.0.0.1:8080/quotes/apple/0
```

```json
{"quote":{"sku":"apple","quantity":3,"total_cents":360,"executed_by":51735},"gateway_pid":51728,"attempts":1}
{"error":"unknown_sku","message":"sku durian is not in the catalog","retry":"settled","attempts":1}
{"error":"invalid_quantity","message":"quantity must be between 1 and 1000","retry":"settled","attempts":1}
```

后两条是 worker 返回的业务错误，跨进程后仍是原来的枚举值。停掉 worker 后，网关再次返回 `dispatch_no_executor`。

调用期限由 `dispatch.timeout` 配置，集群内各进程必须设成同一个值，见 [配置参考](../../docs/CONFIGURATION.md)。行为合同见 [SPEC 第 7.8 节](../../docs/SPEC.md#78-result-dispatch)。

## 测试

```bash
cargo test --locked -p kxed-example-result-dispatch
```

单元测试覆盖错误到分类的映射、`CallRetry` 的重发次数，以及单进程下的本机执行和业务错误。`tests/cluster.rs` 启动网关与 worker 两个真实进程，验证报价在 worker 执行、业务错误跨进程原样返回且不重发、worker 缺席时返回 `not_executed` 的 `dispatch_no_executor` 并重发到上限。
