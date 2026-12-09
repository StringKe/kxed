# Procedure 的 gRPC 导出

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

无需手写 `.proto` 文件或维护第二套代码生成流程，自动根据应用的对外 Procedure 契约动态生成 Protobuf 描述符并在 `POST /kxed.rpc.Kxed/{Method}` 上提供标准 gRPC 服务（复用同一套认证、授权、参数校验、限流与幂等流水线）。

## 快速接入

在 `Cargo.toml` 开启主包 `kxed` 的 `rpc-grpc` 特性（独立组装可依赖 `kxed-plugins = { version = "0.0.19-alpha", features = ["rpc-grpc"] }`）：

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-grpc", "http2"] }
```

编写标准 Procedure 并在 `App` 上注册 `GrpcProceduresPlugin::new()`：

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::rpc::grpc::GrpcProceduresPlugin;
use kxed::prelude::*;

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct SendMessage {
    #[garde(length(min = 1, max = 500))]
    pub text: String,
}

#[mutation(name = "chat.send_message", public)]
pub async fn send_message(_ctx: &AppCtx, input: SendMessage) -> Result<String, AppErr> {
    Ok(format!("sent: {}", input.text))
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(GrpcProceduresPlugin::new())
        .run()
        .await
}
```

## 调用与 `.proto` 导出

- **服务与方法命名规则**：统一生成 `package kxed.rpc;` 下的 `service Kxed`，每个对外 Procedure 映射为一个同名帕斯卡方法，例如 `chat.send_message` 对应 `POST /kxed.rpc.Kxed/ChatSendMessage`（若两个契约折算出相同方法名，启动直接报错拦截；`internal` 契约不导出）。
- **导出 `.proto` 供下游使用**：调用 `GrpcProceduresPlugin::proto()` 即可获取完整 `.proto` 文本，直接交给 `grpcurl -proto` 调试或交由 `protoc` 生成跨语言 gRPC 桩代码。应用若同时拥有手写的原生 `.proto` 服务，仍通过 `kxed::grpc::GrpcRoutes` 挂载，两者路径互不冲突。
- **标准帧与错误 Trailer**：遵循标准 5 字节头 Protobuf 帧格式；业务或框架错误以 trailers-only 响应返回，自动映射 `grpc-status`、百分号编码的 `grpc-message` 以及机器错误码 `kxed-error`。

## 授权与校验

与 `AuthPlugin` 组合使用时，`/kxed.rpc.Kxed/{Method}` 外层允许匿名建立连接与调用 `public` 契约，不会一刀切拦截；调用受保护契约时自动提取请求头中的 `authorization: Bearer <token>` 或 Cookie 会话完成身份认证，随后进入与 `/_rpc` 完全一致的 8 步安全流水线（`role`、`permission`、`can`、Garde 参数校验、`rate_limit` 与幂等键全部原样生效）。

## JSON Schema 到 Protobuf 映射表

| Procedure Schema 类型 | 生成的 Protobuf 类型 |
|---|---|
| 命名结构体 / 内联对象 | 顶层或对应 `message` |
| 数组 `Vec<T>` | `repeated` 字段 |
| `String` / 整数 / 浮点 / `bool` | `string` / `int64` / `double` / `bool` |
| 顶层入参或返回值是标量 | 单字段包装 `message`（字段名为 `value`） |
| 无入参 / 返回 `()` 或 `null` | `kxed.rpc.Empty` |
| 多态联合 `oneOf`、`anyOf` 或动态键值字典 | `string`（承载序列化 JSON 文本） |

`Found<E>` 与业务入参组合时，生成消息包含绑定 `id` 和业务字段。调用必须提供 `id`，数值 `0` 也须显式发送。支持缺省的标量字段使用 `optional`，以区分缺席与零值。旧客户端若省略零值，就沿用缺省行为，重新生成客户端后可显式发送零值。

Protobuf 的 `repeated` 线格式无法区分缺席与空列表。必填列表按空列表解码，可省略的列表字段按缺席解码，并应用 Rust 入参的缺省行为。
