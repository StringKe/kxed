# 用换行符分隔 TCP 消息

用 `nc` 一次发送两行，检查服务能否拆成两帧并逐条回显。

## 启动

HTTP 监听 `127.0.0.1:8080`，TCP 监听 `127.0.0.1:9443`。端口被占用时设置 `KXED__SERVER__TCP__LISTENERS__LINES__BIND` 并同步修改下方请求。

```bash
cargo run --locked -p kxed-example-custom-tcp-framer
```

## 验证

另开终端发送两行文本。

```bash
printf 'hello\nworld\n' | nc 127.0.0.1 9443
```

预期输出。

```console
hello
world
```

测试半包、多帧和过长输入。

```bash
cargo test --locked -p kxed-example-custom-tcp-framer
```

## 源码

[Cargo.toml](Cargo.toml) · [src/main.rs](src/main.rs)
