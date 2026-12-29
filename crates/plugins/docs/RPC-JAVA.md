# 生成 Java 客户端

[官方插件](README.md)

`rpc java` 根据后端的 Procedure 生成一个 Java 类。使用 Java 21 或更高版本，并引入 Jackson 3。示例依赖为 `tools.jackson.core:jackson-databind:3.3.0` 和 `jackson-annotations:2.23`。

## 生成并校验

在服务端启用 `rpc-java`。在包含应用的 Rust 工程中执行命令。

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["rpc-java"] }
```

```bash
cargo run -- rpc describe > server.json
cargo run -- rpc java --package com.example.rpc server.json src/main/java/com/example/rpc/KxedRpc.java
cargo run -- rpc java --check --package com.example.rpc server.json src/main/java/com/example/rpc/KxedRpc.java
```

`rpc describe` 导出 `server.json`。`--package` 指定包名，文件名决定类名。上例生成 `com.example.rpc.KxedRpc`。

在 CI 中先更新 `server.json`，再运行最后一条 `--check` 命令。文件不一致时检查失败，已有文件保持原样。重新运行生成命令并审阅差异。

## 调用查询、变更和订阅

示例假设后端声明了 `orders.create`、`orders.cancel` 和 `orders.feed`。方法名转成驼峰形式，输入类型和结果类型嵌套在 `KxedRpc` 中。

```java
KxedRpc rpc = new KxedRpc(KxedRpc.jdk(URI.create("https://api.example.com"), session::token));

var order = rpc.ordersCreate(new KxedRpc.CreateOrder(2, "A-1", null));
try {
    rpc.ordersCancel(new KxedRpc.OrdersCancelInput(order.id()));
} catch (KxedRpc.RpcException e) {
    if (e.is("order_shipped")) toast(e.getMessage());
    else form.setErrors(e.fields());
}

rpc.ordersFeed(new KxedRpc.Feed(7L)).subscribe(subscriber);
```

| 调用结果 | Java 侧处理 |
| --- | --- |
| 普通查询或变更 | 同步返回结果。失败抛出 `KxedRpc.RpcException`，用 `status()` 和 `code()` 判断原因，`fields()` 和 `violations()` 读取校验错误 |
| 网络中断 | `status() == 0`，错误码为 `rpc_disconnected`。重试写操作前先核对结果 |
| 流式过程或订阅 | 返回 `Flow.Publisher<T>`。虚拟线程按订阅者的 `request(n)` 读取 SSE。断线后由订阅者在 `onError` 决定是否重订 |
| HTTP 426 `rpc_upgrade_required` | 客户端自动发送 `X-Kxed-Api`。重新导出契约并更新客户端 |

## 类型映射与传输边界

| Rust 输入或输出 | 生成类型 |
| --- | --- |
| 结构体 | `record`。字段用 `camelCase`，`@JsonProperty` 保留原始键名 |
| 字符串枚举 | `enum` |
| `#[serde(tag = "..")]` 联合 | 带 `@JsonTypeInfo` 的 `sealed interface`，每个分支对应一个 `record` |
| `Found<E>` 与其他输入 | 合并为含 `id` 的 `record`。无法合并的动态联合使用 `JsonNode` |

`KxedRpc.jdk(baseUrl, tokenSupplier)` 使用 JDK `HttpClient`。传入服务根地址，运行时会拼接 `/_rpc/<过程名>`。令牌提供器在每次请求时读取当前值，返回 `null` 时不附带 Bearer 头。替换成其他 HTTP 客户端时，实现 `HttpTransport.post(name, body, headers)`，保留响应状态、内容类型和可流式读取的响应体。

### 单次选项和失败恢复

每个方法都有接收 `KxedRpc.CallOptions` 的重载。下面的 `requestId` 由调用方为一次业务操作生成并保存，重试同一操作时复用。只有服务端要求二次确认时才附带确认凭据。

```java
var options = KxedRpc.CallOptions.EMPTY
    .withIdempotencyKey(requestId)
    .withPasswordConfirmation(confirmationToken);
rpc.ordersCancel(new KxedRpc.OrdersCancelInput(order.id()), options);
```

- `KxedRpc.PROCEDURES` 提供每个方法的 `kind`、`stream`、`idempotent`。异常可通过 `failureClass()`、`retryAfter()` 和 `details()` 补充判断。写入结果不明确时先查询业务状态。
- 流式请求在订阅者第一次调用 `request(n)` 后启动，`n` 必须大于零。不再消费时调用 `cancel()`。收到 `done` 才正常结束，连接提前关闭会通知 `onError`。
- 见[生成的 Java 运行时代码](../src/rpc/codegen/java/runtime.java)。
