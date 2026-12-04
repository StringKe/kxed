# Java 客户端生成

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

为应用注册 `./app rpc java` 命令行生成器，从后端契约描述文件生成单文件 Java 21 类型化客户端（基于 Jackson 3 与 JDK 内置 `HttpClient` 虚拟线程流处理）。本特性仅注册 CLI 子命令，无需在 `App` 上调用 `.plugin(..)`。

## 快速接入

### 第 1 步：开启特性并生成 `.java` 源文件

在后端 `Cargo.toml` 开启主包 `kxed` 的 `rpc-java` 特性（或独立依赖 `kxed-plugins = { version = "0.0.14-alpha", features = ["rpc-java"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.14-alpha", features = ["rpc-java"] }
```

导出契约描述并指定包名生成客户端类（类名自动取自输出文件名，`--check` 用于门禁校验文件是否已同步更新）：

```bash
cargo run -- rpc describe > server.json
cargo run -- rpc java --package com.example.rpc server.json src/main/java/com/example/rpc/KxedRpc.java
cargo run -- rpc java --check --package com.example.rpc server.json src/main/java/com/example/rpc/KxedRpc.java
```

Java 工程需运行在 **Java 21+** 并引入 `tools.jackson.core:jackson-databind:3.3.0`（含 `jackson-annotations:2.23`）。

### 第 2 步：在 Java 代码中调用

```java
KxedRpc rpc = new KxedRpc(KxedRpc.jdk(URI.create("https://api.example.com"), session::token));

KxedRpc.orders_Order order = rpc.ordersCreate(new KxedRpc.CreateOrder(2, "A-1", null));
try {
    rpc.ordersCancel(new KxedRpc.OrdersCancelInput(order.id()));
} catch (KxedRpc.RpcException e) {
    if (e.is("order_shipped")) toast(e.getMessage());
    else form.setErrors(e.fields());
}

rpc.ordersFeed(new KxedRpc.Feed(7L)).subscribe(subscriber);
```

## 类型映射与传输边界

- **现代 Java 21 类型建模**：所有 DTO 嵌套在客户端类内部，结构体生成为 `record`（字段转 `camelCase` 并附 `@JsonProperty` 保留原始键名）；字符串枚举生成为 `enum`；带标签联合（`#[serde(tag = "..")]`）生成为带 `@JsonTypeInfo` 的 `sealed interface` 加分支 `record`；带 `Found<E>` 的复合输入自动展平合并为含 `id` 的单一 `record`（无法合并的复杂动态联合退回 `JsonNode`）。
- **方法命名与异常结构**：契约名转 `camelCase` 方法（如 `orders.create` -> `ordersCreate`）。普通调用同步返回结果，失败抛出 `KxedRpc.RpcException`（携带 `status`、`code`、`fields`、`violations`，网络中断为 `status = 0`、`code = "rpc_disconnected"`）。
- **响应式流 `Flow.Publisher<T>`**：流式契约与 `#[subscription]` 返回标准 `java.util.concurrent.Flow.Publisher<T>`，在虚拟线程中按订阅方 `request` 背压读取 SSE 帧（不隐式重连，由订阅方在 `onError` 中控制重订策略）。
- **可插拔传输、元数据与逐次请求头**：默认 `KxedRpc.jdk(baseUrl, tokenSupplier)` 使用 JDK `HttpClient`；需要接入 OkHttp 或 Apache HttpClient 时实现单方法接口 `HttpTransport.post(name, body, headers)` 即可。生成的 `KxedRpc.PROCEDURES` 元数据表保留 `idempotent` 标记；每个方法均提供接收 `KxedRpc.CallOptions` 的重载，可逐次透传 `Idempotency-Key`、`X-Password-Confirmation` 或自定义请求头，并自动附带 `X-Kxed-Api` 版本头（过旧客户端收到 426 `rpc_upgrade_required`）。
