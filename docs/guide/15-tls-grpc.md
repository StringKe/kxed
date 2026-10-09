# TLS、HTTP/2 与 gRPC

本篇打开公网 HTTP 端口的 HTTP/2，说明进程内 TLS 的配置，以及把 gRPC 服务挂到同一个端口上的四步。

## 写代码

新建 `Cargo.toml`，`features` 打开 `grpc`，它隐含 `http2` 并提供 `kxed::grpc::status`：

```toml
[package]
name = "guide-tls-grpc"
version = "0.1.0"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["grpc"] }
```

`src/main.rs`：

```rust
use kxed::prelude::*;

#[kxed::tokio::main]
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

HTTP/2 只作用于公网 HTTP 端口，由 `server.http.h2.enabled` 打开。TLS 下按 ALPN 协商；明文下还要 `server.http.h2.h2c = true`，只支持客户端直接发 HTTP/2 前言（prior knowledge），不支持 `Upgrade: h2c`。HTTP/1 客户端照常可用，WebSocket 仍走 HTTP/1 升级。只要 HTTP/2、不接 gRPC 的应用打开 `http2` feature 即可。

## 验证

打开明文 h2c 启动：

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

用 HTTP/2 前言直接请求首页，再用 HTTP/1 请求一次：

```bash exec
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/
```

预期输出：

```text output
2
chat backend
```

## 进程内 TLS

进程内 TLS 打开 facade feature `tls`（aws-lc-rs）或 `tls-ring`（ring），再设 `server.tls.enabled`、`server.tls.cert_path` 与 `server.tls.key_path`。证书按 `server.tls.reload_interval`（默认 30 秒）轮询文件内容热加载，只有新连接使用新证书。management 端口始终明文。

先把 `tls` 加进 `features`，再用自签证书试一次：

```bash
openssl req -x509 -newkey rsa:2048 -nodes -days 7 -subj '/CN=localhost' \
  -addext 'subjectAltName=DNS:localhost' -keyout /tmp/chat-tls.key -out /tmp/chat-tls.crt
KXED__SERVER__TLS__ENABLED=true \
KXED__SERVER__TLS__CERT_PATH=/tmp/chat-tls.crt \
KXED__SERVER__TLS__KEY_PATH=/tmp/chat-tls.key \
KXED__SERVER__HTTP__H2__ENABLED=true \
  cargo run
```

进程在前台运行，另开一个终端访问：

```bash
curl --cacert /tmp/chat-tls.crt --write-out '%{http_version}\n' https://localhost:8080/
```

证书热加载在 Tokio 阻塞线程池上读文件，证书在挂起的网络卷上时 `#[kxed::tokio::main]` 的进程停不下来。打开 `tls` 的应用把 `main` 写成同步函数并调用 `App::run_blocking()`，写法见 [HTTP 扩展](14-http-extras.md)。在反向代理或负载均衡上终止 TLS 同样可行，见 [`deploy/`](../../deploy/README.md)。

## gRPC

gRPC 服务挂在同一个公网 HTTP 端口上，与业务路由共用准入、连接名额与停机收尾，前提是打开 HTTP/2：明文部署设 `server.http.h2.enabled` 与 `server.http.h2.h2c`，TLS 部署按上一节开 `tls`。可编译、带测试的完整工程在 [grpc 示例](../../examples/grpc/README.md)，下面说明接入的四步。

第一步，依赖与代码生成。kxed 依赖开 facade feature `grpc`。示例的 build script 用纯 Rust 的 protox 编译 `.proto`，再交给 `tonic_prost_build::compile_fds` 生成消息与 server、client，构建不需要本机装 protoc；依赖是 `tonic` 0.14（开 `codegen` 与 `router`）、`tonic-prost`、`prost` 0.14，build 依赖是 `protox` 与 `tonic-prost-build`。

第二步，把生成的 server 转成 axum router，经 `App::axum_router` 挂进应用：

<!-- 不编译：GreeterServer 与 GreeterService 由 grpc 示例的 .proto 生成和定义 -->
```rust,ignore
let grpc = tonic::service::Routes::new(GreeterServer::new(GreeterService)).into_axum_router();
let app = App::new().runtime_config(runtime).axum_router(grpc);
```

第三步，在 service 方法里取 `AppCtx`。生成的 trait 方法只收到 `tonic::Request<T>`，没有 axum extractor；框架在准入时把 `RequestContext` 放进请求扩展，tonic 把扩展原样带进 `tonic::Request`，所以用 `AppCtx::from_extensions(request.extensions())` 一行取得，没经过框架 pipeline 时它返回 503、code `request_context_unavailable`：

<!-- 不编译：方法签名由 tonic 生成的 trait 决定 -->
```rust,ignore
use kxed::grpc::status;

async fn archive(&self, request: Request<ArchiveRequest>) -> Result<Response<ArchiveReply>, Status> {
    let ctx = AppCtx::from_extensions(request.extensions()).map_err(status)?;
    let name = request.into_inner().name;
    let handle = ctx.submit(ArchiveGreeting { name }, TaskOptions::default()).await.map_err(status)?;
    Ok(Response::new(ArchiveReply { task_id: handle.id().to_string() }))
}
```

拿到的 `AppCtx` 与 HTTP handler 收到的相同：带本次请求的 request id 与 identity，能读 `App::provide` 与 plugin 注入的 state，也能提交 Task、发布 Event、调用 Resident 与推送。service 结构体不持有 `AppCtx`：state 在启动后才就绪，identity 每次请求都不同。

第四步，把错误转成 gRPC 状态。`?` 不能把 `AppErr` 或 `TaskSubmitError` 直接转成 `tonic::Status`，写 `.map_err(kxed::grpc::status)?`：`status` 收任何能转成 `AppErr` 的错误，message 与 HTTP 响应相同，code 写进元数据 `kxed-error`，`Retry-After` 写进 `retry-after`（503 没有显式退避时为 1）。

`with_detail` 字段写进 `kxed-<key>`（下划线换成连字符，例如 `kxed-task-id`），字段错误按 JSON 写进 `kxed-fields`；值不是可见 ASCII 时改写成同名加 `-bin` 的二进制元数据。gRPC code 先按 `CallFailure` 分类定，再按 HTTP 状态定：

| `AppErr` | gRPC code | 客户端怎么做 |
|---|---|---|
| 分类 `NotExecuted`（503，例如 `task_storage_unavailable`、`authentication_unavailable`） | `UNAVAILABLE` | 确定没有执行，按 `retry-after` 退避后原样重发 |
| 分类 `Indeterminate`（502、504，例如提交结果未知的 `commit_unknown`；也包括记录了该分类的 500） | `UNKNOWN` | 可能已经执行，先按 `kxed-task-id` 或 `kxed-schedule-id` 查询，不要直接重提；不用 `DEADLINE_EXCEEDED`，因为客户端常把它当超时直接重发 |
| 400、422 | `INVALID_ARGUMENT` | 改请求 |
| 401、403 | `UNAUTHENTICATED`、`PERMISSION_DENIED` | 重新登录或换身份 |
| 404 | `NOT_FOUND` | |
| 409 | `ABORTED` | 按 `kxed-error` 区分重复提交与状态冲突 |
| 412 | `FAILED_PRECONDITION` | |
| 413、429 | `RESOURCE_EXHAUSTED` | 429 按 `retry-after` 退避 |
| 408、结局已定的 504 | `DEADLINE_EXCEEDED` | |
| 501 | `UNIMPLEMENTED` | |
| 其余 4xx | `FAILED_PRECONDITION` | |
| 其余 5xx（含 `AppErr::internal` 与 io 错误） | `INTERNAL` | message 固定为 `internal error`，原文只在服务端日志 |

默认 `server.http.grpc.streaming = false`：整个请求体不超过 `server.http.grpc.max_message_bytes`，`handler_timeout` 照常计时，适合一元调用与短的服务端流。这种模式下超限的请求在 handler 之前被拒绝，回 HTTP 413、不带 `grpc-status`，不经上表：tonic 客户端看到 `INTERNAL` 或 `UNKNOWN`，消息里带 `413`。它确定没有执行，缩小请求后可以重发，不要按上表的 `UNKNOWN` 行去查询。

客户端流、双向流或长时间的服务端流要设 `server.http.grpc.streaming = true`，此时不计 `handler_timeout`，按帧检查单条消息上限，超限回 `RESOURCE_EXHAUSTED`，完整规则见 [SPEC 第 1.1 节](../SPEC.md#11-能力边界) 的 gRPC 一行。

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：HTTP/2 与 TLS 的合同
- [grpc 示例](../../examples/grpc/README.md)：`.proto` 生成的 gRPC 服务与 HTTP 共用端口
- [`deploy/`](../../deploy/README.md)：在反向代理上终止 TLS
