# HTTP 路由

用 `App::routes` 读取配置并回显文本，再验证正常请求和超长输入。

## 编写路由与配置

工程环境准备见 [第一个应用](01-start.md)，业务契约写法见 [Procedure](02-procedures.md)。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-http"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = "0.0.19-alpha"
```

新建 `src/web.rs`，声明带范围预检的 `ChatConfig` 配置段，以及读取配置的 `show_config` 和校验文本长度的 `echo` 两个处理函数。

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

读取请求参数时，把需要消费请求体的参数放在最后。

| 参数类型 | 用途 | 参数位置要求 |
| --- | --- | --- |
| `AppCtx` | 读取全局共享状态、类型化配置、当前环境与数据库连接 | 任意位置 |
| `Path<T>` / `Query<T>` | 解析 URL 路径参数或查询字符串，失败返回 400 JSON | 消费请求体的参数之前 |
| `ClientIp` / `RequestScheme` / `PeerAddr` | 提取真实客户端 IP、请求协议或直连对端地址（见 [客户端 IP](25-tls-grpc.md#客户端-ip)） | 消费请求体的参数之前 |
| `Json<T>` / `Form<T>` | 读取并反序列化请求体，格式不合法返回 400 JSON | 必须放在参数列表最后 |

`ChatConfig` 的默认值和范围检查见[配置](03-config.md)。

## 验证

运行 `cargo run`，另开终端分别请求配置、短文本和超长文本。

```bash exec
curl --fail http://127.0.0.1:8080/config; echo
curl --fail -H 'content-type: application/json' -d '{"text":"one two"}' http://127.0.0.1:8080/echo; echo
TEXT=$(head -c 300 /dev/zero | tr '\0' x)
curl --silent --output /dev/null --write-out '%{http_code}\n' \
  -H 'content-type: application/json' -d "{\"text\":\"$TEXT\"}" http://127.0.0.1:8080/echo
```

预期输出如下。

```text output
{"environment":"local","max_text_bytes":256}
{"text":"one two","bytes":7}
400
```

## 自动化测试

用 `TestApp` 检查响应状态和内容。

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

运行 `cargo test`。断言失败时查看 `diagnosis:` 提示和[测试说明](../../crates/kxed/src/testing/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| handler 编译提示提取器 trait 未满足 | `Json<T>` 或 `Form<T>` 消费了请求体，但被放在了 `Path<T>` 或 `AppCtx` 前面 | 将消费请求体的 `Json<T>` / `Form<T>` 移到参数列表最后一位 |
| 编译提示 `takes a kxed MethodRoute` | 误导入了 `axum::routing::get` 而非框架路由构造方法 | 删掉 `axum::routing` 导入，统一使用 `kxed::prelude::*` 中的 `get`、`post` |
| 启动提示路径必须以 `/` 开头 | `router.route("echo", ..)` 漏写了前导斜杠 | 路由路径与分组根路径一律以 `/` 开头（如 `"/echo"`） |

继续阅读 [HTTP 参考](../reference/HTTP.md)、[SPEC 第 5.1 节](../reference/SPEC.md#51-http)、[分页、OpenAPI 与外部 HTTP](22-openapi-http-client.md)、[examples/http-features](../../examples/http-features/README.md)。
