# 通过 gRPC 调用 Procedure

已有 Procedure 需要供 gRPC 客户端调用时，注册 `GrpcProceduresPlugin`。它按契约生成 `kxed.rpc.Kxed` 服务，支持单次请求和服务端流。已有手写的 `.proto` 服务可另开 `grpc`，通过 `kxed::grpc::GrpcRoutes` 挂载。

## 快速接入

```toml
[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-grpc", "http2"] }
```

下面的 `chat.send_message` 接收一段长度为 1 到 500 的文本，返回带 `sent: ` 前缀的字符串。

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

1. 契约名按分段转为方法名。`chat.send_message` 对应 `POST /kxed.rpc.Kxed/ChatSendMessage`。标记为 `internal` 的过程不导出。
2. 插件构建完成后，`proto()` 返回 `Some(&str)`。把文本保存成 `.proto` 后交给 `grpcurl -proto` 或 `protoc`。刚创建的插件尚未生成描述符，返回 `None`。
3. 若启动报两个过程映射到同一方法，修改其中一个契约名，再导出客户端。

## 授权与校验

`public` 过程允许匿名调用。受保护的过程通过 `AuthPlugin` 读取 Bearer 令牌或 Cookie，会执行与 `/_rpc` 相同的授权、Garde 校验、限流与幂等检查。

客户端按标准 5 字节帧头解码 Protobuf。失败时检查 `grpc-status`、百分号编码的 `grpc-message` 和机器错误码 `kxed-error`。在响应正文开始前失败时，服务端可只发 trailers。

| 失败类别 | gRPC 状态 | 处理 |
| --- | --- | --- |
| `NotExecuted` | 14 `UNAVAILABLE` | 确认服务恢复后重试 |
| `Indeterminate` | 2 `UNKNOWN` | 查询业务结果，避免重复写入 |
| `Settled` | 按[状态映射](../src/rpc/grpc/status.rs)返回 | 例如 3 检查参数，16 检查凭据，7 检查权限 |

## JSON Schema 到 Protobuf 映射表

| Procedure Schema 类型 | 生成的 Protobuf 类型 |
|---|---|
| 命名结构体 / 内联对象 | 顶层或对应 `message` |
| 数组 `Vec<T>` | `repeated` 字段 |
| `String` / 整数 / 浮点 / `bool` | `string` / `int64` / `double` / `bool` |
| 顶层入参或返回值是标量 | 单字段包装 `message`（字段名为 `value`） |
| 无入参 / 返回 `()` 或 `null` | `kxed.rpc.Empty` |
| 多态联合 `oneOf`、`anyOf` 或动态键值字典 | `string`（承载序列化 JSON 文本） |

- `Found<E>` 与业务字段合并时，必须传 `id`，即使值为 0。
- 有默认值的标量使用 `optional`。旧客户端省略零值时会应用默认值，需要显式传 0 时重新生成客户端。
- `repeated` 无法区分空列表与缺席。必填列表解码为空，可省略列表按缺席处理。
