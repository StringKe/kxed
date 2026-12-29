# 通过 gRPC 调用 Procedure

[官方插件](README.md)

已有 Procedure 需要供 gRPC 客户端调用时，注册 `GrpcProceduresPlugin`。它按契约生成 `kxed.rpc.Kxed` 服务，支持单次请求和服务端流。已有手写的 `.proto` 服务可另开 `grpc`，通过 `kxed::grpc::GrpcRoutes` 挂载。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["rpc-grpc", "http2"] }
```

编译 `http2` 后还要打开运行时配置。默认 `server.http.h2.enabled` 和 `server.http.h2.h2c` 都为 `false`。下表按客户端与应用进程之间的连接方式选择。

| 连接方式 | 应用配置 | 客户端 |
| --- | --- | --- |
| 直连明文 HTTP/2 | 同时打开 `server.http.h2.enabled` 与 `server.http.h2.h2c` | 使用 h2c 的 prior knowledge 模式，例如本地 `grpcurl -plaintext` |
| 应用直接终止 TLS | 增加 `tls` 特性，打开 `server.http.h2.enabled` 与 `server.tls.enabled`，配置证书和私钥 | 通过 TLS 的 ALPN 协商 `h2`，无需开启 h2c |
| 代理终止 TLS | 按代理到应用的实际连接选择上面一行。内网明文 HTTP/2 仍需开启 h2c | 确认代理回源支持 HTTP/2 并能转发 trailers |

在本地运行以下命令，可让同一明文端口接收 HTTP/1.1 和 HTTP/2。只打开 h2c 却没有启用 HTTP/2 时，配置预检会失败。握手和证书检查步骤见[第 25 章](../../../docs/guide/25-tls-grpc.md)。

```bash
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

下例的 `chat.send_message` 接收一段长度为 1 到 500 的文本，返回带 `sent: ` 前缀的字符串。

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
        .plugin(
            GrpcProceduresPlugin::new()
                .with_field_numbers_json(include_str!("../grpc-field-numbers.json")),
        )
        .run()
        .await
}
```

## 调用、基线与 `.proto` 导出

1. 过程名按分段转换成方法名。`chat.send_message` 对应 `POST /kxed.rpc.Kxed/ChatSendMessage`。标记为 `internal` 的过程不导出。两个名字映射为同一个方法时启动失败，需要修改其中一个契约名。
2. [插件构建](../src/rpc/grpc/mod.rs)时生成描述符和服务方法表。只有已经完成构建的同一个插件实例才能通过 `proto()` 取到 `Some(&str)`、通过 `field_numbers_json()` 取到当前规范化基线 JSON。单独新建的实例返回 `None`。
3. 取得描述文本后保存为 `.proto`，交给 `grpcurl -proto` 或 `protoc`。过程名、输入或输出改动后，用新描述重新生成客户端。普通 `rpc describe` 的 JSON 文件不能直接当作 Protobuf 描述。

### 字段编号基线与跨版本演进

Protobuf 线缆格式按字段编号而非字段名解码。为了避免同一 API 世代内新增或删除字段导致字段号错位，`GrpcProceduresPlugin` 默认要求显式传入检入应用仓库的字段编号基线，且框架不隐式写盘：

- **生产接入**：调用 `.with_field_numbers_json(include_str!("../grpc-field-numbers.json"))` 传入基线。已有字段沿用旧号，已删字段的编号写入 `reserved` 且不再复用，新增字段从历史最大号加 1 追加。
- **不兼容阻断**：缺基线、基线编号冲突、或已有字段的 Protobuf 类型或 `repeated` 属性发生变化时，配置预检与构建直接报错，阻止带错位描述符上线。破坏性改动应递增 API 世代或改用新过程名。
- **导出与更新基线**：首次接入时调用 `GrpcProceduresPlugin::export_field_numbers_json(None)` 生成初始基线检入仓库；后续增删字段后传入旧基线 `export_field_numbers_json(Some(old_json))` 更新基线文件。
- **不做跨版本演进**：仅限本地测试、原型或客户端与服务端严格同步替换的场景，可显式调用 `.with_ephemeral_field_numbers()` 跳过基线校验。

### 长连接与消息大小

`server.http.grpc.max_message_bytes` 默认 4 MiB。默认的非流式处理用它限制整个 gRPC 请求体，普通 HTTP 请求的超时策略仍然生效。

需要接收长时间传输的 gRPC 消息流时，开启 `server.http.grpc.streaming`，同时启用 HTTP/2。对实际使用 HTTP/2 的 gRPC 请求，[准入层](../../kxed/src/protocol/http/admission.rs)改按帧检查单条消息大小，并放宽普通请求体和处理函数的总时限。此设置不改变 Procedure 的调用签名。`GrpcProceduresPlugin` 仍然只接收单条输入，可返回单次结果或服务端流。

## 授权与校验

`public` 过程允许匿名调用。受保护的过程使用 [AuthPlugin](AUTH.md) 识别的身份。请求上下文没有身份时，可从 `Authorization: Bearer <token>` 解析令牌。Cookie 请求还会检查来源。调用进入 Procedure 的授权、Garde 校验、限流与幂等检查。

| 观察到的现象 | 排查入口 |
| --- | --- |
| HTTP 415 | 检查 `Content-Type`，应为 `application/grpc` 或对应的 `application/grpc+` 子类型 |
| 请求无法解码 | 发送一条未压缩 Protobuf 消息，5 字节帧头由值为 0 的压缩标记和 4 字节大端长度组成。此入口不支持客户端流和压缩帧 |
| 接口要求版本或二次验证 | 通过 gRPC metadata 传递 API 版本、`Idempotency-Key` 或 `X-Password-Confirmation`，见[调用元数据](../src/rpc/grpc/service/mod.rs) |
| 已收到 HTTP 响应但没有结果 | 检查 `grpc-status`、百分号编码的 `grpc-message` 和机器错误码 `kxed-error`。在正文开始前失败时，服务端可直接返回 trailers |

按[帧定义](../src/rpc/grpc/service/frame.rs)解码响应。服务端流可能在已经交付部分结果后失败，消费方还要检查最终状态。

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
