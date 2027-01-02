# HTTP 路由

用 `App::routes` 挂载两个 HTTP 路由，一个显示当前长度限制，一个回显文本和字节数。用英文、中文和超长输入核对这条限制在哪一步生效。

## 编写路由与配置

这里直接定义路径、请求体和响应，适合已有 HTTP 客户端的接口。若还要让同一个业务操作通过 RPC 调用或生成类型化客户端，见 [Procedure](02-procedures.md)。工程环境准备见[第一个应用](01-start.md)。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-http"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/web.rs`。`check_chat` 在启动时检查配置值，防止把无效上限带到线上。`echo` 在每个请求里检查文本占用的 UTF-8 字节数。两个检查分别处理配置错误和用户输入错误。

```rust
use kxed::prelude::*;

#[derive(Deserialize, ConfigSection)]
#[config(check = check_chat)]
pub(crate) struct ChatConfig {
    #[config(default = 256)]
    pub(crate) max_text_bytes: usize,
}

fn check_chat(config: &ChatConfig) -> Result<(), String> {
    if (1..=4096).contains(&config.max_text_bytes) {
        Ok(())
    } else {
        Err("max_text_bytes must be in 1..=4096".into())
    }
}

#[derive(Serialize)]
pub(crate) struct ConfigView {
    environment: String,
    max_text_bytes: usize,
}

pub(crate) async fn show_config(ctx: AppCtx) -> Result<Json<ConfigView>, AppErr> {
    let chat = ctx.config::<ChatConfig>()?;
    Ok(Json(ConfigView {
        environment: ctx.environment()?,
        max_text_bytes: chat.max_text_bytes,
    }))
}

#[derive(Deserialize)]
pub(crate) struct EchoRequest {
    text: String,
}

#[derive(Serialize)]
pub(crate) struct EchoResponse {
    text: String,
    bytes: usize,
}

pub(crate) async fn echo(
    ctx: AppCtx,
    Json(request): Json<EchoRequest>,
) -> Result<Json<EchoResponse>, AppErr> {
    let chat = ctx.config::<ChatConfig>()?;
    if request.text.len() > chat.max_text_bytes {
        return Err(AppErr::bad_request(format!(
            "text exceeds {} bytes",
            chat.max_text_bytes
        )));
    }
    Ok(Json(EchoResponse {
        bytes: request.text.len(),
        text: request.text,
    }))
}
```

新建 `src/main.rs`，通过 `App::routes` 将两个函数挂载到 `/config` 与 `/echo`。

```rust
mod web;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo));
        })
        .run()
        .await
}
```

## 请求提取与类型化配置

`echo` 先拿到 `AppCtx`，再把请求体解析成 `EchoRequest`。请求体只能读一遍，所以把读取正文的提取器放在最后。解析失败时不会调用 `echo`。

| 参数类型 | 用途 | 参数位置要求 |
| --- | --- | --- |
| `AppCtx` | 读取共享状态、类型化配置和当前环境。注册数据库插件后还可读取连接 | 消费请求体的参数之前 |
| `Path<T>` / `Query<T>` | 解析 URL 路径参数或查询字符串，失败返回 400 JSON | 消费请求体的参数之前 |
| `ClientIp` / `RequestScheme` / `PeerAddr` | 提取真实客户端 IP、请求协议或直连对端地址（见 [客户端 IP](25-tls-grpc.md#客户端-ip)） | 消费请求体的参数之前 |
| `Json<T>` / `Form<T>` | 读取并反序列化请求体，数据格式错误返回 400，媒体类型不匹配返回 415 | 必须放在参数列表最后 |

不提供配置文件时，`ChatConfig` 的 `max_text_bytes` 默认为 256。`/config` 只返回示例需要的两个字段。实际服务应限制谁能查看配置，并逐个选择可公开的字段，避免泄露凭据。

## 验证

运行 `cargo run`，另开终端依次读取配置，提交英文和中文短句，再故意超过长度限制。

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
curl --fail -H 'content-type: application/json' -d '{"text":"one two"}' http://127.0.0.1:8080/echo; echo
curl --fail -H 'content-type: application/json' -d '{"text":"你好"}' http://127.0.0.1:8080/echo; echo
TEXT=$(head -c 300 /dev/zero | tr '\0' x)
curl --silent --output /dev/null --write-out '%{http_code}\n' \
  -H 'content-type: application/json' -d "{\"text\":\"$TEXT\"}" http://127.0.0.1:8080/echo
```

使用默认配置时，应看到以下结果。

```text output
{"environment":"local","max_text_bytes":256}
{"text":"one two","bytes":7}
{"text":"你好","bytes":6}
400
```

「你好」在 UTF-8 下占 6 字节。这里统计的是解码后的 `text`，不包含 JSON 的键名和引号。最后一个请求有 300 个单字节字符，能解析成 JSON，但超过了 256 字节的业务上限。把命令中的 300 分别改成 256 和 257，前者应返回 200，后者应返回 400。

同样是请求失败，修正的位置取决于哪一步先拒绝了输入。

| 看到的结果 | 下一步 |
| --- | --- |
| 415 `unsupported_media_type` | 发送 JSON 时加上 `Content-Type: application/json` |
| 400 `invalid_json` | 检查 JSON 语法和字段类型，例如 `text` 必须是字符串 |
| 400，正文提示 `text exceeds 256 bytes` | 缩短文本或按业务需要修改 `max_text_bytes` |
| 413 | 先查[请求体上限](../reference/LIMITS.md)。监听端口限制的是整段请求体，只调大文本上限无法解决 |

要核对配置预检，可在另一个终端执行 `KXED__CHAT__MAX_TEXT_BYTES=0 cargo run -- config check`，应提示范围为 1 到 4096。去掉临时变量后重新预检。再用 `KXED__CHAT__MAX_TEXT_BYTES=6 cargo run` 重启示例，先查 `/config`，再观察「你好」通过而 `one two` 超限。覆盖顺序见[配置](03-config.md)。

要把内部接口从主端口分离，见[独立 HTTP 监听](../reference/HTTP.md#独立-http-监听)。用[独立 JSON-RPC 教程](32-jsonrpc-listener.md)可同时验证内部地址可用、主地址访问相同路径返回 404。若要在启动和 `config check` 时强制核对所有路由（含分组、域名组与挂载路由）都显式声明了授权意图，在顶层调用 `router.require_route_auth_decls()`，见[声明授权意图](../reference/HTTP.md#声明授权意图)。

## 自动化测试

恢复默认上限后，用 `TestApp` 检查 `/echo` 的状态码和 `bytes` 字段。测试只挂载了回显路由，前面的 `/config` 和配置预检需要另行验证。

在 `Cargo.toml` 末尾追加：

```toml
[dev-dependencies]
kxed = { version = "0.0.19-alpha", features = ["testing"] }
```

新建 `src/tests.rs`。

```rust
use crate::web;
use kxed::prelude::*;

#[kxed::tokio::test]
async fn echo_counts_bytes() {
    let app = App::new().routes(|router| {
        router.route("/echo", post(web::echo));
    });
    let running = kxed::testing::TestApp::start(app).await.unwrap();
    running
        .post_json("/echo", &kxed::serde_json::json!({ "text": "one two" }))
        .await
        .assert_status(200)
        .assert_json_path("/bytes", 7);
    running.shutdown().await.unwrap();
}
```

挂上测试模块后，到这一步 `src/main.rs` 的完整内容是：

```rust
#[cfg(test)]
mod tests;
mod web;

use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router
                .route("/config", get(web::show_config))
                .route("/echo", post(web::echo));
        })
        .run()
        .await
}
```

运行 `cargo test`。断言失败时查看 `diagnosis:` 提示和[测试说明](../reference/TESTING.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| handler 编译提示提取器 trait 未满足 | `Json<T>` 或 `Form<T>` 消费了请求体，但被放在了 `Path<T>` 或 `AppCtx` 前面 | 将消费请求体的 `Json<T>` / `Form<T>` 移到参数列表最后一位 |
| 编译提示 `takes a kxed MethodRoute` | 误导入了 `axum::routing::get` 而非框架路由构造方法 | 删掉 `axum::routing` 导入，统一使用 `kxed::prelude::*` 中的 `get`、`post` |
| 启动提示路径必须以 `/` 开头 | `router.route("echo", ..)` 漏写了前导斜杠 | 路由路径与分组根路径一律以 `/` 开头（如 `"/echo"`） |

继续阅读 [HTTP 参考](../reference/HTTP.md)、[SPEC 第 5.1 节](../reference/SPEC.md#51-http)、[分页、OpenAPI 与外部 HTTP](22-openapi-http-client.md)、[examples/http-features](../../examples/http-features/README.md)。
