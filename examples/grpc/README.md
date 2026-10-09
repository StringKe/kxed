# grpc

用 `.proto` 生成 tonic service，挂到 kxed 的公网 HTTP 端口，service 方法通过 `AppCtx` 读应用 state。gRPC 与普通 HTTP 路由共用同一个端口，请求照常经过框架的准入、连接名额、gRPC 消息上限与停机收尾。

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
```

`SayHello` 回问候语、本进程累计应答数 `greeted` 与本次请求的 `request_id`；`Countdown` 是服务端流，依次回 3、2、1。

## 分步说明

### 1. 从 .proto 生成代码

`proto/greeter.proto` 声明 `Greeter` service：一元调用 `SayHello`，服务端流 `Countdown`。`build.rs` 用 [protox](https://crates.io/crates/protox) 把 `.proto` 编成 `FileDescriptorSet`，再交给 `tonic_prost_build::compile_fds` 生成消息与 server、client 代码。protox 是纯 Rust 实现，构建不需要本机安装 `protoc`；已经装了 `protoc` 的项目也可以直接用 `tonic_prost_build::compile_protos`。`src/main.rs` 用 `tonic::include_proto!("kxed.example.greeter")` 引入生成的模块。

依赖版本与 kxed 锁定的 tonic 一致：`tonic` 0.14 开 `codegen` 与 `router`，消息编解码用 `tonic-prost` 与 `prost` 0.14。

### 2. 挂进 kxed

生成的 `GreeterServer` 经 tonic `Routes::into_axum_router()` 转成 axum router，再交给 `App::axum_router`，与 `routes` 注册的业务路由合并到同一张 graph：

```rust
tonic::service::Routes::new(GreeterServer::new(GreeterService)).into_axum_router()
```

多个 service 用 `Routes::add_service` 依次加入，或各自转成 router 后多次调用 `axum_router`。

### 3. 在 service 里取 AppCtx

生成的 trait 方法只收到 `tonic::Request<T>`，没有 axum extractor。框架在准入时把 `RequestContext` 放进 HTTP 请求扩展，tonic 把扩展原样带进 `tonic::Request`，所以 `src/greeter.rs` 的 `app_ctx` 这样取：

```rust
request.extensions().get::<RequestContext>().cloned().map(AppCtx::with_request)
```

得到的 `AppCtx` 与 HTTP handler 收到的相同：带本次请求的 request id 与 identity，能读 `App::provide` 和 plugin 注入的 state，也能调用提交 Task、发布 Event、取 Resident 与推送的扩展 trait。本示例用它读 `Greeted` 计数器。service 结构体本身不持有 `AppCtx`：进程级 state 在启动后才就绪，请求级的 identity 每次调用都不同。

### 4. 限额与流式开关

默认 `server.http.grpc.streaming = false`：整个请求体不超过 `server.http.grpc.max_message_bytes`，超限回 HTTP 413，`handler_timeout` 照常计时，适合一元调用与短的服务端流。客户端流、双向流或长时间的服务端流打开 `server.http.grpc.streaming = true`，此时不计 `handler_timeout`，按帧检查单条消息上限，超限回 `RESOURCE_EXHAUSTED`。规则见 [SPEC 第 1.1 节](../../docs/SPEC.md#11-能力边界) 的 gRPC 一行。

生产环境在进程内开 TLS（facade feature `tls`，`server.tls.*`）或由负载均衡器终止 TLS 后用 h2c 转发，见 [GUIDE 第 12 节](../../docs/GUIDE.md#http2-与-tls)。

## 测试

```bash
cargo test --locked -p kxed-example-grpc
```

`src/tests.rs` 启动应用，用生成的 `GreeterClient` 经真实 TCP 连接调用：两次 `SayHello` 拿到递增的 `greeted` 与不同的 `request_id`，空名字回 `INVALID_ARGUMENT` 且不计数；`Countdown` 按顺序回 3、2、1，超过 100 回 `INVALID_ARGUMENT`。
