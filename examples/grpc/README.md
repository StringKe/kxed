# grpc

演示将 `.proto` 生成的 tonic gRPC 服务与普通 HTTP 路由挂载在同一个端口上，共享框架的连接限额、请求上下文、后台持久 Task 与优雅停机。

## 核心看点

- `build.rs` 使用纯 Rust 的 `protox` 与 `tonic_prost_build` 编译 `proto/greeter.proto`，本机无需安装 `protoc`。
- 启用 `grpc` feature（自动开启 `http2`），通过 `kxed::grpc::GrpcRoutes` 将生成服务并入 `App::axum_router`。
- 在 tonic 方法内一行 `kxed::grpc::ctx(&request)?` 取出 `AppCtx`，直接读写应用状态并提交后台持久 Task。
- 使用 `kxed::grpc::status` 将 `AppErr`、`TaskSubmitError` 等按 `CallFailure` 分类映射为标准 gRPC 状态码及 `kxed-error`、`retry-after` 响应头，规则见 [教程的 gRPC 一节](../../docs/guide/25-tls-grpc.md#grpc)。

## 本地运行

示例默认开启 `server.http.h2.enabled` 与明文 `h2c`，Task 默认持久化到工作目录的 `kxed-tasks.sqlite`，监听 `127.0.0.1:8080`：

```bash
cargo run --locked -p kxed-example-grpc
```

## 验证请求

另开终端，用 [grpcurl](https://github.com/fullstorydev/grpcurl) 依次验证一元调用、服务端流式推送与后台归档任务提交：

```bash
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/SayHello
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"from":3}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Countdown
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Archive
```

预期 `SayHello` 返回问候文本、累计计数 `greeted` 与 `request_id`；`Countdown` 流式输出 `3`、`2`、`1`；`Archive` 返回新提交的 `task_id`（若名字超 64 字节则返回 `RESOURCE_EXHAUSTED` 与 `kxed-error: task_too_large`）。查看路由表与运行测试套件：

```bash
cargo run --locked -p kxed-example-grpc -- routes
cargo test --locked -p kxed-example-grpc
```

## 接入要点

1. 挂载服务：将生成的 `GreeterServer` 包入 `GrpcRoutes`（多服务用 `GrpcRoutes::add_service` 叠加）：

<!-- 不编译：摘自 src/greeter.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
GrpcRoutes::new(GreeterServer::new(GreeterService))
```

2. 提取上下文：从 `tonic::Request` 读取框架准入阶段注入的上下文句柄：

<!-- 不编译：摘自 src/greeter.rs，完整代码由 examples 门禁编译 -->
```rust,ignore
let ctx = kxed::grpc::ctx(&request)?;
```

3. 流式开关与 TLS：默认 `server.http.grpc.streaming = false` 限制整包体积并计请求超时；长连接流式服务开启 `streaming = true` 改为按帧限长，见 [SPEC 第 1.1 节](../../docs/SPEC.md#11-能力边界) 与 [进程内 TLS](../../docs/guide/25-tls-grpc.md#进程内-tls)。

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [proto/greeter.proto](proto/greeter.proto)、[build.rs](build.rs) | 声明 `Greeter` 服务契约并在编译期生成 Rust 桩代码 |
| [src/main.rs](src/main.rs) | 开启 HTTP/2 与明文 `h2c`，注入计数器状态并挂载 gRPC 路由 |
| [src/greeter.rs](src/greeter.rs) | 实现 `SayHello`、`Countdown` 与 `Archive`，演示上下文提取与状态码映射 |
| [src/archive.rs](src/archive.rs) | 定义后台持久任务 `ArchiveGreeting` 与内存归档列表 |
| [src/tests.rs](src/tests.rs)、[tests/routes.rs](tests/routes.rs) | 真实 TCP 客户端调用测试与 `routes --json` 命令断言 |
