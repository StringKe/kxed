# TLS、HTTP/2 与 gRPC

在同一端口验证 HTTP/1.1 和明文 HTTP/2。需要 HTTPS 或已有 `.proto` 时，再接入 TLS 或 gRPC。

## 开启 HTTP/2 端口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-tls-grpc"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["grpc"] }
```

新建 `src/main.rs`，挂载首页路由并启动应用。

```rust
use kxed::prelude::*;

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .routes(|router| {
            router.route("/", get(index));
        })
        .run()
        .await
}

async fn index() -> &'static str {
    "chat backend\n"
}
```

`grpc` 自动启用 `http2`。只需 HTTP/2 时可以单独启用 `http2`。

## 验证

通过环境变量打开明文 HTTP/2（h2c）并启动进程：

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

另开终端发起两次请求，先用 HTTP/2，再用 HTTP/1.1。需要支持 HTTP/2 的 `curl`。

```bash exec
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/
```

预期输出如下。

```text output
2
chat backend
```

第一条命令返回协议版本 `2`，第二条普通请求正常返回 `chat backend`，说明双协议在同一端口共存生效。

## 进程内 TLS

也可在[反向代理](../../deploy/README.md)终止 TLS。下面只验证应用直接提供 HTTPS 的情况。

开启 `tls` 特性后，可在本地生成自签证书验证 HTTPS 与 ALPN HTTP/2：

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/chat-tls.key -out /tmp/chat-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/chat-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/chat-tls.key \
KXED__SERVER__HTTP__H2__ENABLED=true \
  cargo run
```

另开终端用 HTTPS 请求，输出协议版本 `2`：

```bash
curl --cacert /tmp/chat-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

## 客户端 IP

用 `ClientIp` 提取来源地址，按 IP 限流用 `client.bucket()`。禁止直接信任客户端传来的 `X-Forwarded-For`。

在代理后面注册 `SecurityPlugin`，将示例网段改为实际受信任的代理地址，并让网关覆盖同名转发头。

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

生产配置见[安全说明](../../SECURITY.md)。

### 请求协议与对端地址

`RequestScheme` 表示客户端使用的协议。`PeerAddr` 是与应用直连的对端，经过代理时通常是代理节点。

## gRPC

1. 开启 `grpc`，按[构建脚本](../../examples/grpc/build.rs)从 `.proto` 生成服务。
2. 用 `GrpcRoutes` 挂载服务，在 tonic 方法内用 `kxed::grpc::ctx(&request)?` 读取上下文。
3. 用 `grpcurl` 分别测试单次调用、流式响应和归档任务。完整命令与错误映射见 [gRPC 示例](../../examples/grpc/README.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 明文 gRPC 客户端连 `8080` 握手失败 | 默认端口仅开 HTTP/1.1，未打开明文 HTTP/2（h2c）支持 | 同时开启 `server.http.h2.enabled = true` 与 `server.http.h2.h2c = true`（或配置进程内 TLS） |
| 挂在反向代理后 `ClientIp` 全是代理内网 IP | 未启用可信代理转发头解析策略 | 注册 `SecurityPlugin` 并配置 `security.trusted_proxy.policy = "forwarded_headers"` 与代理 `cidrs` |
| gRPC 双向长流运行几十秒后被自动断开 | 默认 `server.http.grpc.streaming = false` 按普通请求套用了 `handler_timeout` | 在配置中设 `server.http.grpc.streaming = true` 切换为流式帧限额模式 |

继续阅读 [SPEC 第 5.1 节](../reference/SPEC.md#51-http)、[grpc 示例](../../examples/grpc/README.md)、[`deploy/`](../../deploy/README.md)。
