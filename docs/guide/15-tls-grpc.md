# TLS、HTTP/2 与 gRPC

本篇打开公网 HTTP 端口的 HTTP/2，说明进程内 TLS 的配置，以及把 gRPC 服务挂到同一个端口上的四步。

## 写代码

新建 `Cargo.toml`，`features` 打开 `grpc`，它隐含 `http2` 并提供 `kxed::grpc::ctx` 与 `kxed::grpc::status`：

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

进程内 TLS 打开 facade feature `tls`（aws-lc-rs）或 `tls-ring`（ring），再设 `server.tls.enabled`、`server.tls.cert_path` 与 `server.tls.key_path`。换证书时直接覆盖这两个文件，进程会自己加载，新连接用新证书；热加载与端口范围见 [SPEC 的 TLS 与 HTTP/2](../SPEC.md#tlshttp2-与-http-层可选能力)。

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

在反向代理或负载均衡上终止 TLS 同样可行，见 [`deploy/`](../../deploy/README.md)。

## 客户端 IP

审计日志、登录记录和按 IP 的业务判断要取发起请求的客户端地址。handler 参数写 `ClientIp`（prelude 已引入），不要自己读 `X-Forwarded-For`。已有 `ctx` 时也可以调用 `ctx.client_ip()`，它返回 `Option<IpAddr>`：HTTP 请求里与 `ClientIp` 是同一个地址，WebSocket 连接上是握手请求的地址（与 `ws.client_ip()` 相同），Task、Cron 与业务 TCP/UDP 没有 HTTP 请求，得到 `None`：

<!-- 不编译：片段，完整的登录限流写法见 Security README -->
```rust,ignore
async fn sign_in(client: ClientIp, ctx: AppCtx) -> Result<StatusCode, AppErr> {
    tracing::info!(%client, "sign-in attempt");
    ctx.rate_limiter()?.check(&SIGN_IN_QUOTA, &client.bucket().to_string()).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

按来源计数时 key 用 `client.bucket()`，不直接用 `ClientIp` 里的地址：它把 IPv6 聚合到 /64，与 Security 的限流同一口径，攻击者换地址后缀拿不到新额度，原因见 [SECURITY.md](../../SECURITY.md#http-与-websocket-默认防线)。

客户端直连应用时这就是连接对端。部署在反向代理之后时注册 `SecurityPlugin`，声明信任代理写入的转发头，并列出各层代理的网段：

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

框架从 `X-Forwarded-For` 的最右一项向左跳过这些网段里的地址，第一个不在其中的地址就是客户端；客户端自己写在左侧的伪造项不会被读到。三种转发头按 `X-Forwarded-For`、`Forwarded`、`X-Real-IP` 的顺序只取第一种：没有 `X-Forwarded-For` 时 `Forwarded` 的 `for=` 走同样规则，两者都没有才取 `X-Real-IP`，它的值落在这些网段里时是代理自己的地址，按取不到来源处理（503）。连接对端不在 `cidrs` 里的请求忽略转发头，按对端计。`cidrs` 留空时只信任一层代理，取最右一项。

入口代理必须覆盖写入或删除它不生成的转发头，例如只写 `Forwarded` 的代理要删掉客户端带来的 `X-Forwarded-For`；`cidrs` 只决定多跳链路里跳过哪几层，挡不住入口代理透传的伪造头。规则与多层代理的部署要求见 [SECURITY.md](../../SECURITY.md)。

`security.trusted_proxy` 是唯一要写的代理配置。Security 的限流、Fly 登录失败的来源计数、Livecell 的转发准入和 WebSocket 的按来源连接配额都读同一个 `ClientIp`，Fly 后台的部署步骤见 [Fly 教程的部署到反向代理之后](../FLY-GUIDE.md#部署到反向代理之后)。SSE、流式 gRPC 与业务 TCP 的按来源连接配额在 Security 之前判定，仍按连接对端计，经代理接入时把代理网段写进 `server.connections.exempt_sources`。

## gRPC

gRPC 服务挂在同一个公网 HTTP 端口上，与业务路由共用准入、连接名额与停机收尾，前提是打开 HTTP/2：明文部署设 `server.http.h2.enabled` 与 `server.http.h2.h2c`，TLS 部署按上一节开 `tls`。可编译、带测试的完整工程在 [grpc 示例](../../examples/grpc/README.md)，下面说明接入的四步。

第一步，依赖与代码生成。kxed 依赖开 facade feature `grpc`。示例的 build script 用纯 Rust 的 protox 编译 `.proto`，再交给 `tonic_prost_build::compile_fds` 生成消息与 server、client，构建不需要本机装 protoc；依赖是 `tonic` 0.14（开 `codegen`）、`tonic-prost`、`prost` 0.14，build 依赖是 `protox` 与 `tonic-prost-build`。

第二步，把生成的 server 包进 `kxed::grpc::GrpcRoutes`，经 `App::axum_router` 挂进应用：

<!-- 不编译：GreeterServer 与 GreeterService 由 grpc 示例的 .proto 生成和定义 -->
```rust,ignore
let app = App::new().axum_router(kxed::grpc::GrpcRoutes::new(GreeterServer::new(GreeterService)));
```

`GrpcRoutes` 的写法与 tonic `Routes` 相同，多个 service 用 `add_service` 依次加入；它记下每个 service 的名字，`./app routes` 为每个 service 列出一行 kind 为 `grpc` 的 `/<package.Service>/*`。未登记的 service 回 HTTP 404，tonic 客户端收到 `UNIMPLEMENTED`。

第三步，在 service 方法里用 `kxed::grpc::ctx(&request)?` 取 `AppCtx`。生成的 trait 方法只收到 `tonic::Request<T>`，没有 axum extractor；它的错误已经是 `tonic::Status`，直接 `?`：

<!-- 不编译：方法签名由 tonic 生成的 trait 决定 -->
```rust,ignore
use kxed::grpc::status;

async fn archive(&self, request: Request<ArchiveRequest>) -> Result<Response<ArchiveReply>, Status> {
    let ctx = kxed::grpc::ctx(&request)?;
    let name = request.into_inner().name;
    let handle = ctx.submit(ArchiveGreeting { name }).await.map_err(status)?;
    Ok(Response::new(ArchiveReply { task_id: handle.id().to_string() }))
}
```

拿到的 `AppCtx` 与 HTTP handler 收到的相同：带本次请求的 request id 与 identity，能读 `App::provide` 与 plugin 注入的 state，也能提交 Task、发布 Event、调用 Resident 与推送。service 结构体不持有 `AppCtx`：state 在启动后才就绪，identity 每次请求都不同。

第四步，把错误转成 gRPC 状态。`?` 不能把 `AppErr` 或 `TaskSubmitError` 直接转成 `tonic::Status`，写 `.map_err(kxed::grpc::status)?`：`status` 收任何能转成 `AppErr` 的错误，message 与 HTTP 响应相同，code 写进元数据 `kxed-error`，`Retry-After` 写进 `retry-after`（503 没有显式退避时为 1）。

`with_detail` 字段写进 `kxed-<key>`（下划线换成连字符，例如 `kxed-task-id`），字段错误按 JSON 写进 `kxed-fields`；值不是可见 ASCII 时改写成同名加 `-bin` 的二进制元数据。gRPC code 先按 `CallFailure` 分类定，再按 HTTP 状态定：

| `AppErr` | gRPC code | 客户端怎么做 |
|---|---|---|
| 分类 `NotExecuted`（503，例如 `task_storage_unavailable`、`authentication_unavailable`） | `UNAVAILABLE` | 确定没有执行，按 `retry-after` 退避后原样重发 |
| 分类 `Indeterminate`（502、504，例如提交结果未知的 `task_commit_unknown`；没有记录分类的 500 也在这里，包括 `AppErr::internal` 与 io 错误） | `UNKNOWN` | 可能已经执行，先按 `kxed-task-id` 或 `kxed-schedule-id` 查询，不要直接重提；不用 `DEADLINE_EXCEEDED`，因为客户端常把它当超时直接重发 |
| 400、422 | `INVALID_ARGUMENT` | 改请求 |
| 401、403 | `UNAUTHENTICATED`、`PERMISSION_DENIED` | 重新登录或换身份 |
| 404 | `NOT_FOUND` | |
| 409 | `ABORTED` | 按 `kxed-error` 区分重复提交与状态冲突 |
| 412 | `FAILED_PRECONDITION` | |
| 413、429 | `RESOURCE_EXHAUSTED` | 429 按 `retry-after` 退避 |
| 408、结局已定的 504 | `DEADLINE_EXCEEDED` | |
| 501 | `UNIMPLEMENTED` | |
| 其余 4xx | `FAILED_PRECONDITION` | |
| 记录了 `Settled` 分类的其余 5xx（例如 `dispatch_encode_failed`） | `INTERNAL` | 重发得到同样结果，按 `kxed-error` 修代码或数据 |

`AppErr::internal` 与 io 错误的 message 固定为 `internal error`，原文只写进服务端日志。

默认 `server.http.grpc.streaming = false`：整个请求体不超过 `server.http.grpc.max_message_bytes`，`handler_timeout` 照常计时，适合一元调用与短的服务端流。这种模式下超限的请求在 handler 之前被拒绝，回 HTTP 413、不带 `grpc-status`，不经上表：tonic 客户端看到 `INTERNAL` 或 `UNKNOWN`，消息里带 `413`。它确定没有执行，缩小请求后可以重发，不要按上表的 `UNKNOWN` 行去查询。

客户端流、双向流或长时间的服务端流要设 `server.http.grpc.streaming = true`，此时不计 `handler_timeout`，按帧检查单条消息上限，超限回 `RESOURCE_EXHAUSTED`，完整规则见 [SPEC 第 1.1 节](../SPEC.md#11-能力边界) 的 gRPC 一行。

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：HTTP/2 与 TLS 的合同
- [grpc 示例](../../examples/grpc/README.md)：`.proto` 生成的 gRPC 服务与 HTTP 共用端口
- [`deploy/`](../../deploy/README.md)：在反向代理上终止 TLS
