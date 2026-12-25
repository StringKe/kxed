# 在独立端口提供 JSON-RPC

让本机工具在单独的端口读取服务状态。验证主端口不会接收这条路由，再用相差一个字节的两个请求检查大小限制。

## 创建工程

使用当前仓库的 `JsonRpcRouter`。在仓库根目录可以直接执行 `cargo xtask guide-check --only docs/guide/32-jsonrpc-listener.md` 运行本篇。手动创建项目时先确认所用版本包含[独立监听](../../crates/plugins/docs/RPC-JSONRPC.md)，验证命令需要 `curl` 和 `jq`。

新建 `Cargo.toml`。

```toml
[package]
name = "guide-jsonrpc-listener"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["rpc-jsonrpc"] }
```

新建 `src/main.rs`。

```rust
use kxed::plugins::rpc::jsonrpc::{JsonRpcRouter, JsonRpcStrictSingleOptions};
use kxed::prelude::*;
use kxed::serde_json::json;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    let internal = JsonRpcRouter::new()
        .with_path("/rpc")
        .with_strict_single(JsonRpcStrictSingleOptions::new())
        .with_max_body_bytes(128)
        .with_method_handler("service.status", |_| async {
            Ok(json!({"state": "running"}))
        })
        .into_listener_service()?
        .with_loopback_only(true);

    App::new()
        .http_listener("internal", internal)
        .run()
        .await
}
```

这里只返回固定值。本机其他进程也能连接回环端口。接入受保护的数据时，用 `with_authenticator` 校验身份，并对方法和资源授权。严格单请求模式只校验请求格式。

## 验证

在项目目录启动服务。配置里的 `INTERNAL` 对应代码里注册的 `internal`。

```bash run
KXED__SERVER__HTTP__LISTENERS__INTERNAL__BIND=127.0.0.1:18081 cargo run
```

另开终端。第一次读到原请求的 `id` 和业务状态。第二次把同一个请求发到主端口，检查 HTTP 状态码。

```bash exec
body='{"jsonrpc":"2.0","id":"check","method":"service.status","params":{}}'
curl -fsS -H 'Content-Type: application/json' -d "$body" http://127.0.0.1:18081/rpc | jq -r '[.id, .result.state] | join(" ")'
curl -sS -o /dev/null -w '%{http_code}\n' -H 'Content-Type: application/json' -d "$body" http://127.0.0.1:8080/rpc
```

```text output
check running
404
```

再用空格补足 JSON 的长度。`--data-binary` 会保留空格，避免请求体长度变化。

```bash exec
body='{"jsonrpc":"2.0","id":"check","method":"service.status","params":{}}'
for size in 128 129; do
  printf '%-*s' "$size" "$body" | curl -sS -o /dev/null -w '%{http_code}\n' -H 'Content-Type: application/json' --data-binary @- http://127.0.0.1:18081/rpc
done
```

```text output
200
413
```

用 `Ctrl-C` 停止服务。若要在关闭公共入口的进程中保留回环监听，先看[绑定策略](../reference/HTTP.md#独立-http-监听)。遇到 503 时另查[进程内在途请求体总预算](../reference/CONFIGURATION.md#配置键)。
