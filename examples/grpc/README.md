# grpc

用 `.proto` 生成 tonic service，挂到 kxed 的公网 HTTP 端口，service 方法通过 `kxed::grpc::ctx` 取得 `AppCtx`，读应用 state、提交 Task，错误经 `kxed::grpc::status` 转成 gRPC 状态。gRPC 与普通 HTTP 路由共用同一个端口，请求照常经过框架的准入、连接名额、gRPC 消息上限与停机收尾。

## 运行

```bash
cargo run --locked -p kxed-example-grpc
```

示例默认打开 `server.http.h2.enabled` 与 `server.http.h2.h2c`，明文 gRPC 客户端直接发 HTTP/2 前言。用 [grpcurl](https://github.com/fullstorydev/grpcurl) 调用：

```bash
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/SayHello
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"from":3}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Countdown
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Archive
```

`SayHello` 回问候语、本进程累计应答数 `greeted` 与本次请求的 `request_id`；`Countdown` 是服务端流，依次回 3、2、1；`Archive` 提交一个 Task 并回 `task_id`，示例没有打开 `seaorm-*`，Task 存储没写 `tasks.storage.url` 时是工作目录下的 `kxed-tasks.sqlite`（规则见 [CONFIGURATION](../../docs/CONFIGURATION.md) 的 `tasks.storage.url` 行）。

## 分步说明

### 1. 从 .proto 生成代码

`proto/greeter.proto` 声明 `Greeter` service：一元调用 `SayHello`，服务端流 `Countdown`。`build.rs` 用 [protox](https://crates.io/crates/protox) 把 `.proto` 编成 `FileDescriptorSet`，再交给 `tonic_prost_build::compile_fds` 生成消息与 server、client 代码。protox 是纯 Rust 实现，构建不需要本机安装 `protoc`；已经装了 `protoc` 的项目也可以直接用 `tonic_prost_build::compile_protos`。`src/main.rs` 用 `tonic::include_proto!("kxed.example.greeter")` 引入生成的模块。

kxed 依赖开 facade feature `grpc`（隐含 `http2`，并提供 `kxed::grpc::GrpcRoutes` 与 `kxed::grpc::status`）；进程内 TLS 再加 `tls`。tonic 版本与 kxed 锁定的一致：`tonic` 0.14 开 `codegen`，消息编解码用 `tonic-prost` 与 `prost` 0.14。本仓库的版本统一登记在根 `Cargo.toml` 的 `[workspace.dependencies]`。

```toml
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["grpc"] }
tonic = { version = "0.14", default-features = false, features = ["codegen"] }
```

### 2. 挂进 kxed

生成的 `GreeterServer` 包进 `kxed::grpc::GrpcRoutes`，再交给 `App::axum_router`，与 `routes` 注册的业务路由合并到同一张 graph：

<!-- 不编译：摘自 src/greeter.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
GrpcRoutes::new(GreeterServer::new(GreeterService))
```

多个 service 用 `GrpcRoutes::add_service` 依次加入，写法与 tonic `Routes` 相同。`GrpcRoutes` 记下每个 service 的名字，`cargo run --locked -p kxed-example-grpc -- routes` 在 `/` 之外列出一行 kind 为 `grpc` 的 `/kxed.example.greeter.Greeter/*`；未登记的 service 回 HTTP 404，tonic 客户端收到 `UNIMPLEMENTED`。

### 3. 在 service 里取 AppCtx

生成的 trait 方法只收到 `tonic::Request<T>`，没有 axum extractor。框架在准入时把 `RequestContext` 放进 HTTP 请求扩展，tonic 把扩展原样带进 `tonic::Request`，所以一行取得：

<!-- 不编译：摘自 src/greeter.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
let ctx = kxed::grpc::ctx(&request)?;
```

请求没有经过 kxed 的 pipeline 时返回 `UNAVAILABLE`，`kxed-error` 为 `request_context_unavailable`。

得到的 `AppCtx` 与 HTTP handler 收到的相同：带本次请求的 request id 与 identity，能读 `App::provide` 和 plugin 注入的 state，也能调用提交 Task、发布 Event、取 Resident 与推送的扩展 trait。本示例的 `SayHello` 用它读 `Greeted` 计数器，`Archive` 用它提交 `ArchiveGreeting` Task。service 结构体本身不持有 `AppCtx`：进程级 state 在启动后才就绪，请求级的 identity 每次调用都不同。

### 4. 错误转成 gRPC 状态

`kxed::grpc::status` 收任何能转成 `AppErr` 的错误（`AppErr` 本身、`TaskSubmitError`、`ResidentError`、`RateLimitError` 等），所以能力调用写成 `.map_err(kxed::grpc::status)?`。它先按 `CallFailure` 分类决定 gRPC code：可重发的 503 回 `UNAVAILABLE`，结果未知（Task 提交的 `task_commit_unknown` 等 502、504）回 `UNKNOWN`，客户端按 `kxed-task-id` 查询而不是直接重提；结局已定的按 HTTP 状态映射，完整对照见 [教程的 gRPC 一节](../../docs/guide/15-tls-grpc.md#grpc)。错误码写进元数据 `kxed-error`，退避写进 `retry-after`。`Archive` 的 Task 输入上限是 64 字节，名字过长时提交失败，客户端收到 `RESOURCE_EXHAUSTED` 与 `kxed-error: task_too_large`。

### 5. 限额与流式开关

默认 `server.http.grpc.streaming = false`：整个请求体不超过 `server.http.grpc.max_message_bytes`，超限回 HTTP 413，`handler_timeout` 照常计时，适合一元调用与短的服务端流。客户端流、双向流或长时间的服务端流打开 `server.http.grpc.streaming = true`，此时不计 `handler_timeout`，按帧检查单条消息上限，超限回 `RESOURCE_EXHAUSTED`。规则见 [SPEC 第 1.1 节](../../docs/SPEC.md#11-能力边界) 的 gRPC 一行。

生产环境在进程内开 TLS（facade feature `tls`，`server.tls.*`）或由负载均衡器终止 TLS 后用 h2c 转发，见 [教程的 TLS 一篇](../../docs/guide/15-tls-grpc.md#进程内-tls)。

## 测试

```bash
cargo test --locked -p kxed-example-grpc
```

`src/tests.rs` 启动应用，用生成的 `GreeterClient` 经真实 TCP 连接调用：两次 `SayHello` 拿到递增的 `greeted` 与不同的 `request_id`，空名字回 `INVALID_ARGUMENT` 且不计数；`Countdown` 按顺序回 3、2、1，超过 100 回 `INVALID_ARGUMENT`；`Archive` 提交的 Task 执行完后名字出现在 `Archived` 里，200 字节的名字回 `RESOURCE_EXHAUSTED` 与 `kxed-error: task_too_large` 且不执行。`tests/routes.rs` 运行编译出的 binary 的 `routes --json`，`Greeter` service 是一行 method 为 `POST`、kind 为 `grpc` 的 `/kxed.example.greeter.Greeter/*`。
