# TLS、HTTP/2 与 gRPC

先让同一个端口接受 HTTP/1.1 和明文 HTTP/2，再换成 HTTPS 验证证书与协议协商。最后用已有的 `.proto` 服务检查 gRPC 调用。

## 开启 HTTP/2 端口

新建 `Cargo.toml`。

```toml
[package]
name = "guide-tls-grpc"
version = "0.0.19-alpha"
edition = "2024"
rust-version = "1.101.0"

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

当前程序只挂载了 `GET /`。`grpc` 特性会启用 `http2`，但还要注册服务才能调用 gRPC 方法。只需要 HTTP/2 时，依赖里可以单独选 `http2`。

## 验证

用两个开关启动明文端口。`enabled` 允许 HTTP/2，`h2c` 让服务端从连接开头识别 HTTP/2 前言。只开 `h2c` 会在启动检查时报错。

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

另开终端，先用 `curl --version` 查看功能列表是否含 `HTTP2`。第一条请求直接发送 HTTP/2 前言。服务端不支持从 HTTP/1.1 通过 `Upgrade: h2c` 升级，明文测试要保留 `--http2-prior-knowledge`。

```bash exec
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/
```

预期输出如下。

```text output
2
chat backend
```

第一条命令丢弃响应体，只输出协议版本。出现 `2` 说明该连接走了 HTTP/2。第二条命令用普通明文请求读取首页，应返回 `chat backend`。若只有第二条成功，先确认客户端支持 HTTP/2，再检查两个启动变量是否传给了正在监听 8080 的进程。

## 进程内 TLS

先停止上面的进程，释放 8080 端口。把 `Cargo.toml` 中的依赖特性改为 `features = ["grpc", "tls"]`。下例要求 OpenSSL 支持 `-addext`，在本机生成 7 天有效的证书。执行前确认示例路径没有要保留的证书或私钥。

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/chat-tls.key -out /tmp/chat-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/chat-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/chat-tls.key \
KXED__SERVER__HTTP__H2__ENABLED=true \
  cargo run
```

另开终端请求 `https://localhost:8080/`。自签证书的备用名称只有 `localhost`，请保留这个主机名。`--cacert` 只给这次请求指定信任的证书。

```bash
curl --cacert /tmp/chat-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

正常时先看到 `chat backend`，随后一行是 `2`。若能看到首页却显示 `1.1`，TLS 已建立，需检查客户端和服务端是否都支持通过 ALPN 协商 `h2`。若在握手时就失败，检查证书路径、主机名和有效期。先修正验证失败的原因，保留证书校验。

生产部署可在[反向代理](../../deploy/README.md)终止 TLS。公网连接协商出 HTTP/2 后，还要单独确认代理回源的协议。回源用明文 HTTP/2 时，应用仍需要 h2c，代理也要保留 gRPC 的尾部状态。

应用自行终止 TLS 时换用受信任的证书。需要自动签发时启用 `tls-acme` 和 `server.tls.acme.enabled`，准备域名验证和持久化证书缓存。自签测试不覆盖自动签发，详见[证书配置](../reference/CONFIGURATION.md)。

## 客户端 IP

用 `ClientIp` 提取来源地址，按 IP 限流用 `client.bucket()`。不要直接信任客户端传来的 `X-Forwarded-For`，客户端可以随意填写它。

走代理时，在 `Cargo.toml` 启用 `security` 并注册 `SecurityPlugin`。

将下面的示例网段换成真正直连应用的代理地址范围，让代理覆盖客户端发来的同名转发头。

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

先停掉本章的首页服务。在仓库根目录按 [gRPC 示例](../../examples/grpc/README.md)启动带 `Greeter` 的应用。示例复用 8080 端口，客户端用 `-plaintext` 和仓库中的协议文件，首页应显示 `grpc example`。如果还显示 `chat backend`，当前端口仍由本章的首页服务占用。

先调用 `SayHello`，检查回复中有 `Hello, Ada`。再用 `from = 3` 调用 `Countdown`，应按顺序收到 3、2、1。调用 `Archive` 返回的任务 ID 只确认任务已提交，归档结果由[示例测试](../../examples/grpc/src/tests.rs)核对。

已有 `.proto` 时，参照[构建脚本](../../examples/grpc/build.rs)生成 tonic 服务，用 [`GrpcRoutes`](../../examples/grpc/src/greeter.rs) 挂载。方法里通过 `kxed::grpc::ctx(&request)?` 读取上下文。若要直接暴露已有 Procedure，参阅 [Procedure 的 gRPC 接口](../../crates/plugins/docs/RPC-GRPC.md)。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 明文 gRPC 客户端连 `8080` 握手失败 | 默认端口仅开 HTTP/1.1，未打开明文 HTTP/2（h2c）支持 | 同时开启 `server.http.h2.enabled = true` 与 `server.http.h2.h2c = true`。改用进程内 TLS 时不需要 `h2c`，但仍要开启 `h2.enabled` |
| 挂在反向代理后 `ClientIp` 全是代理内网 IP | 未启用可信代理转发头解析策略 | 注册 `SecurityPlugin` 并配置 `security.trusted_proxy.policy = "forwarded_headers"` 与代理 `cidrs` |
| 长时间上传多条 gRPC 消息后中断 | 默认按整个请求体计大小，且受普通请求超时约束 | 确认请求使用 HTTP/2，按需设置 `server.http.grpc.streaming = true`。仍要检查单条消息大小、空闲时长和代理超时 |

继续阅读 [SPEC 第 5.1 节](../reference/SPEC.md#51-http)、[grpc 示例](../../examples/grpc/README.md)、[`deploy/`](../../deploy/README.md)。
