# 在同一端口调用 HTTP 和 gRPC

准备 `grpcurl`。示例用 [protox](build.rs) 构建协议，编译时不依赖系统安装的 `protoc`。HTTP 首页、一次问候、服务端倒计时和异步归档共用 8080 端口。

配置步骤见 [TLS、HTTP/2 与 gRPC 教程](../../docs/guide/25-tls-grpc.md)。

## 启动

服务监听 `127.0.0.1:8080`，允许明文 HTTP/2。归档任务写入 `kxed-tasks.sqlite`。

```bash
cargo run --locked -p kxed-example-grpc
```

## 验证

另开终端先执行 `curl --fail http://127.0.0.1:8080/`，应显示 `grpc example`。再用同一个端口调用 `SayHello`、`Countdown` 和 `Archive`。示例直接读取仓库中的协议文件，不依赖服务反射。

```bash
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/SayHello
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"from":3}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Countdown
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Archive
```

| 调用 | 成功结果 | 边界 |
| --- | --- | --- |
| `SayHello` | `Hello, Ada`、进程内递增计数和请求编号 | 空名字返回 `INVALID_ARGUMENT` |
| `Countdown` | 服务端依次发送 3、2、1 | `from` 超过 100 时返回 `INVALID_ARGUMENT`，0 不发送计数 |
| `Archive` | 返回异步归档任务 ID | [任务声明](src/archive.rs)限制输入载荷为 64 字节。用 200 个 ASCII 字符作名字的测试返回 `RESOURCE_EXHAUSTED` 和 `task_too_large` |

任务 ID 只表示提交成功。[行为测试](src/tests.rs)会等待任务进入终态，确认 `Ada` 实际进入归档结果，超限请求没有追加记录。若 HTTP 首页正常而 `grpcurl` 失败，核对 `-plaintext`、协议文件路径以及是否覆盖了示例的 HTTP/2 和 h2c 配置。

以下命令分别列出路由和运行测试。

```bash
cargo run --locked -p kxed-example-grpc -- routes
cargo test --locked -p kxed-example-grpc
```

## 源码

[proto/greeter.proto](proto/greeter.proto) · [build.rs](build.rs) · [src/main.rs](src/main.rs) · [src/greeter.rs](src/greeter.rs) · [src/archive.rs](src/archive.rs) · [src/tests.rs](src/tests.rs) · [tests/routes.rs](tests/routes.rs)
