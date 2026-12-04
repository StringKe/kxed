# TLS、HTTP/2 与 gRPC

内部服务与前端调用优先用 `Procedure`，需要对接跨语言 `.proto` 契约或直接在进程内终止 HTTPS 时使用本篇能力。本篇开启 HTTP/2 双协议端口，并配置进程内 TLS、可信代理真实 IP 与 gRPC 服务。

## 开启 HTTP/2 端口

工程基础见 [第一个应用](01-start.md) 与 [HTTP 路由](18-http.md)。

第 1 步，新建 `Cargo.toml`，开启 `grpc` 特性（自动包含 `http2`；若仅需 HTTP/2 而不接 gRPC，改开 `http2` 特性即可）：

```toml
[package]
name = "guide-tls-grpc"
version = "0.0.18-alpha"
edition = "2024"
rust-version = "1.98.1"

[dependencies]
kxed = { version = "0.0.18-alpha", features = ["grpc"] }
```

第 2 步，挂载首页路由并启动应用，写 `src/main.rs`：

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

同一个监听端口可根据配置同时服务 HTTP/1.1、WebSocket 与 HTTP/2：

| 部署场景 | 需要开启的配置项 | 协议协商方式 |
| --- | --- | --- |
| 默认 HTTP/1.1 与 WebSocket | 无需额外配置 | 标准 HTTP/1.1 与 `Upgrade: websocket` |
| HTTPS 下的 HTTP/2 | `server.http.h2.enabled = true` + TLS 证书 | 握手阶段通过 TLS ALPN 自动协商 `h2` 或 `http/1.1` |
| 内网明文 HTTP/2（h2c） | `server.http.h2.enabled = true` 且 `server.http.h2.h2c = true` | 客户端以 HTTP/2 prior knowledge 直连，普通 HTTP/1.1 请求照常兼容 |

## 验证

通过环境变量打开明文 HTTP/2（h2c）并启动进程：

```bash run
KXED__SERVER__HTTP__H2__ENABLED=true KXED__SERVER__HTTP__H2__H2C=true cargo run
```

另开终端，分别用 HTTP/2 prior knowledge 和普通 HTTP/1.1 访问同一端口：

```bash exec
curl --silent --http2-prior-knowledge --output /dev/null --write-out '%{http_version}\n' http://127.0.0.1:8080/
curl --fail --silent http://127.0.0.1:8080/
```

预期输出：

```text output
2
chat backend
```

第一条命令返回协议版本 `2`，第二条普通请求正常返回 `chat backend`，说明双协议在同一端口共存生效。

## 进程内 TLS

生产环境既可以在入口反向代理上终止 TLS（见 [`deploy/`](../../deploy/README.md)），也可以让应用进程直接终止 TLS（规格细节见 [SPEC 的 TLS 与 HTTP/2](../SPEC.md#tlshttp2-与-http-层可选能力)）：

- **启用方式**：在 `Cargo.toml` 中开启 `tls`（基于 aws-lc-rs）或 `tls-ring`（基于 ring）特性，并设置 `server.tls.enabled = true`、`server.tls.cert_path` 与 `server.tls.key_path`。
- **零停机证书续期**：证书更新后直接覆盖磁盘上的证书与私钥文件，后续新握手会自动加载新证书，无需重启服务进程。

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

记录审计日志、做登录防刷或地域判断时，统一使用框架提供的 `ClientIp` 提取器（或 `ctx.client_ip()`），切勿手工解析 `X-Forwarded-For` 请求头。

在 handler 参数中提取 `ClientIp` 即可取得真实来源地址：

<!-- 不编译：示意片段，完整的登录限流写法见 Security README -->
```rust,ignore
async fn sign_in(client: ClientIp, ctx: AppCtx) -> Result<StatusCode, AppErr> {
    kxed::tracing::info!(%client, "sign-in attempt");
    ctx.rate_limiter()?.check(&SIGN_IN_QUOTA, &client.bucket().to_string()).await?;
    Ok(StatusCode::NO_CONTENT)
}
```

- **IPv6 网段归并**：按 IP 限流计数时请用 `client.bucket()` 作为 key，它会将同一用户的 `/64` IPv6 地址段归并为同一个桶，防止频繁更换地址后缀绕过限流（见 [`SECURITY.md`](../../SECURITY.md#http-与-websocket-默认防线)）。
- **非 HTTP 上下文**：HTTP handler 与 WebSocket（`ws.client_ip()`）返回握手来源 IP；后台 Task、Cron 等无请求来源的上下文中 `ctx.client_ip()` 返回 `None`。

部署在反向代理之后时注册 `SecurityPlugin`，并在安全配置文件中声明可信代理网段：

```toml
# config/security.toml
[trusted_proxy]
policy = "forwarded_headers"
cidrs = ["10.0.0.0/16", "172.16.0.0/12"]
```

- **可信链剥离规则**：仅当直连本进程的对端 IP 落在 `cidrs` 内（留空则只信最外层一跳代理）时，框架才依次从 `X-Forwarded-For`、`Forwarded`（`for=`）或 `X-Real-IP` 中从右向左剥离可信代理地址，取第一个非代理地址作为 `ClientIp`（入口网关必须覆盖客户端伪造的同名头）。
- **全栈统一限流口径**：Security 限流、Fly 登录保护（见 [Fly 反向代理部署](../../crates/livecell/docs/FLY-GUIDE.md#部署到反向代理之后)）与长连接并发配额均按 `ClientIp` 统计；经代理接入的原生 TCP 需把代理网段填入 `server.connections.exempt_sources`。

### 请求协议与对端地址

除了真实客户端 IP，handler 还可以按需提取客户端看到的协议与直连对端地址：

- **`RequestScheme`**：返回客户端实际使用的 `Http` 或 `Https`。在可信代理 `forwarded_headers` 策略下读取 `X-Forwarded-Proto`，否则根据进程内是否开启 TLS 判定；拼 OAuth 回调地址与 `security.https_redirect` 均共用该判定。
- **`PeerAddr(addr)`**：始终返回与当前进程直接建立 TCP 连接的对端 `SocketAddr`（经过反向代理时即代理节点的地址）。

在 handler 中同时提取请求协议、直连对端地址与真实客户端地址的写法如下：

<!-- 不编译：示意片段，提取器均由 prelude 导出 -->
```rust,ignore
async fn callback_url(scheme: RequestScheme, PeerAddr(proxy): PeerAddr, client: ClientIp) -> String {
    kxed::tracing::debug!(%proxy, %client, "building callback");
    format!("{scheme}://app.example.com/oauth/callback")
}
```

## gRPC

开启 HTTP/2 后，可将 tonic 生成的 gRPC 服务挂在同一公网端口上，与 HTTP 共用连接准入、限流与优雅停机（完整可运行工程见 [grpc 示例](../../examples/grpc/README.md)）：

1. **添加构建与运行依赖**：应用开启 `grpc` 特性，运行期加入 `tonic` 0.14（开 `codegen`）、`tonic-prost` 与 `prost` 0.14，构建期在 `build.rs` 中使用纯 Rust 的 `protox` 配合 `tonic-prost-build` 编译 `.proto` 文件（无需本机预装 `protoc`）。
2. **挂载服务路由**：用 `kxed::grpc::GrpcRoutes` 包装生成的 Server（多服务链式调 `.add_service(..)`），通过 `App::axum_router` 挂入应用；运行 `./app routes` 会列出 `grpc` 类型的 `/<package.Service>/*`。

将生成的 gRPC 服务挂载到 `App` 的写法如下：

<!-- 不编译：GreeterServer 与 GreeterService 由 grpc 示例生成和定义 -->
```rust,ignore
let app = App::new().axum_router(kxed::grpc::GrpcRoutes::new(GreeterServer::new(GreeterService)));
```

3. **读取上下文与转换错误**：方法内调 `kxed::grpc::ctx(&request)?` 取 `AppCtx`，错误统一用 `.map_err(kxed::grpc::status)?` 转为 `tonic::Status`（自动写入 `kxed-error`、`retry-after` 与 `kxed-fields` 元数据）。

在 tonic 方法内提取请求上下文并提交后台任务的写法如下：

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

`kxed::grpc::status` 将应用错误映射为标准 gRPC 状态码的规则如下：

| 应用错误类型 | 映射的 gRPC 状态码 | 调用方处理方式 |
| --- | --- | --- |
| `NotExecuted` 分类（503，如存储或认证暂不可用） | `UNAVAILABLE` | 请求确定未执行，按 `retry-after` 等待后可安全原样重试 |
| `Indeterminate` 分类（502/504）及未分类 500 / IO 错误 | `UNKNOWN` | 结果未定，先按返回的 `kxed-runtime-id` 等标识查询状态，勿盲目重发 |
| 400、422 参数或校验失败 | `INVALID_ARGUMENT` | 按 `kxed-fields` 修正请求参数 |
| 401 未认证、403 无权限 | `UNAUTHENTICATED`、`PERMISSION_DENIED` | 刷新凭据或更换有权限的账号 |
| 404 资源不存在 | `NOT_FOUND` | 核对目标资源标识 |
| 409 冲突 | `ABORTED` | 读取 `kxed-error` 区分幂等重提与业务状态冲突 |
| 412 及其他 4xx 前置条件失败 | `FAILED_PRECONDITION` | 刷新前置状态后再试 |
| 413 包体过大、429 触发限流 | `RESOURCE_EXHAUSTED` | 缩减请求体，或按 `retry-after` 退避 |
| 408 及结果已定的 504 超时 | `DEADLINE_EXCEEDED` | 按超时失败处理 |
| 501 未实现 | `UNIMPLEMENTED` | 接口尚未提供 |
| `Settled` 分类的其余 5xx（如编码失败） | `INTERNAL` | 重试结果不变，按 `kxed-error` 排查服务端代码或数据 |

- **一元调用与长流模式切换**：默认 `server.http.grpc.streaming = false` 适用于普通一元调用与短流，整包受 `max_message_bytes` 与 `handler_timeout` 约束；若服务包含双向流或长生命周期流，设置 `server.http.grpc.streaming = true` 改为按单帧限制大小且不计整次请求超时（见 [SPEC 第 1.1 节](../SPEC.md#11-能力边界)）。

## 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 明文 gRPC 客户端连 `8080` 握手失败 | 默认端口仅开 HTTP/1.1，未打开明文 HTTP/2（h2c）支持 | 同时开启 `server.http.h2.enabled = true` 与 `server.http.h2.h2c = true`（或配置进程内 TLS） |
| 挂在反向代理后 `ClientIp` 全是代理内网 IP | 未启用可信代理转发头解析策略 | 注册 `SecurityPlugin` 并配置 `security.trusted_proxy.policy = "forwarded_headers"` 与代理 `cidrs` |
| gRPC 双向长流运行几十秒后被自动断开 | 默认 `server.http.grpc.streaming = false` 按普通请求套用了 `handler_timeout` | 在配置中设 `server.http.grpc.streaming = true` 切换为流式帧限额模式 |

## 参考

- [SPEC 第 5.1 节](../SPEC.md#51-http)：HTTP/2、TLS 与 gRPC 接入规格
- [grpc 示例](../../examples/grpc/README.md)：包含 `.proto` 编译、服务实现与客户端测试的完整工程
- [`deploy/`](../../deploy/README.md)：生产环境反向代理 TLS 终止与容器部署模板
