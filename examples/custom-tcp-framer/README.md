# 用换行符分隔 TCP 消息

用 `nc` 一次发送两行，检查服务能否拆成两帧并逐条回显。

分帧规则见 [TCP 与 UDP 手册](../../docs/reference/TCP-UDP.md)。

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

换行符 `LF` 结束一帧，响应保留发送顺序。预期输出如下。

```console
hello
world
```

向同一连接分两次写一帧。第一段还没有换行，解码器应等待后续字节。补齐后只回显一行 `hello`。

```bash
{ printf 'hel'; sleep 1; printf 'lo\n'; } | nc 127.0.0.1 9443
```

`NewlineCodec::decode` 保留未完成的帧，从已扫描位置继续查找 `LF`。只有 `LF` 会被移除，输入 `CRLF` 时 `CR` 仍属于内容。编码器拒绝内含换行或超过 `MAX_TCP_PAYLOAD` 的消息，传输层上限额外预留一个换行字节。要传含换行的正文，改用长度分帧或其他明确的协议。

没有响应时先请求 `http://127.0.0.1:8080/`，应返回 `newline-framed TCP backend`，再核对 TCP 监听地址和行尾。下面的单元测试覆盖半包、一次多帧和分段扫描。

```bash
cargo test --locked -p kxed-example-custom-tcp-framer
```

## 源码

[Cargo.toml](Cargo.toml) · [src/main.rs](src/main.rs)
