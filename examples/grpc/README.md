# 在同一端口调用 HTTP 和 gRPC

准备 `grpcurl`。测试一次问候、服务端倒计时和异步归档，三个调用共用 8080 端口。

## 启动

服务监听 `127.0.0.1:8080`，允许明文 HTTP/2。归档任务写入 `kxed-tasks.sqlite`。

```bash
cargo run --locked -p kxed-example-grpc
```

## 验证

另开终端调用 `SayHello`、`Countdown` 和 `Archive`。

```bash
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/SayHello
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"from":3}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Countdown
grpcurl -plaintext -import-path examples/grpc/proto -proto greeter.proto \
  -d '{"name":"Ada"}' 127.0.0.1:8080 kxed.example.greeter.Greeter/Archive
```

应依次看到问候与计数、3 到 1 的倒计时、归档任务 ID。名字超过 64 字节时，归档请求返回 `RESOURCE_EXHAUSTED` 和 `task_too_large`。用下列命令查看路由和测试。

```bash
cargo run --locked -p kxed-example-grpc -- routes
cargo test --locked -p kxed-example-grpc
```

## 源码

[proto/greeter.proto](proto/greeter.proto) · [build.rs](build.rs) · [src/main.rs](src/main.rs) · [src/greeter.rs](src/greeter.rs) · [src/archive.rs](src/archive.rs) · [src/tests.rs](src/tests.rs) · [tests/routes.rs](tests/routes.rs)
