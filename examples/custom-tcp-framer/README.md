# Custom TCP framer

给要接入自有二进制或文本协议的开发者：业务 TCP 换成 newline 分帧，HTTP、Presence 与退出路径与其他 kxed 应用相同。

## 演示的能力

- `App::tcp("lines", TcpService::new(echo).with_codec(..))` 注册具名业务 TCP 监听
- 每条连接一个实现 `kxed::net::codec::Decoder` 与 `Encoder<Bytes>` 的 codec（tokio-util codec 的再导出）
- `with_max_frame_len` 限制不完整 wire frame 占用的内存，解码后的 payload 上限仍是 `kxed::limits::MAX_TCP_PAYLOAD`

## 怎么跑

```bash
cargo run --locked -p kxed-example-custom-tcp-framer
```

HTTP 监听 `127.0.0.1:8080`，业务 TCP 监听 `127.0.0.1:9443`。TCP 地址取 `server.tcp.listeners.lines.bind`，缺省沿用 `server.tcp.bind`，环境变量写 `KXED__SERVER__TCP__LISTENERS__LINES__BIND`。另开一个终端：

```bash
printf 'hello\nworld\n' | nc 127.0.0.1 9443
```

## 预期输出

每行原样回显，一次写入的两帧各自返回：

```text
hello
world
```

## 看什么

- `NewlineCodec` 记住已扫描过的前缀，partial read 之后只扫描新到的字节，一次 read 里的多个 frame 逐个解出。
- payload 超过 65536 bytes 时解码返回 `Reject::TooLarge`，连接按框架的超限规则处理。
- `encode` 每次追加恰好一个完整 wire frame，拒绝协议自身表示不了的 payload，例如含换行的内容。

## 关键代码

- [src/main.rs](src/main.rs)：`NewlineCodec` 的 `decode` 与 `encode`、echo handler 与 App 组装，文件末尾是 codec 单元测试。

## 测试

```bash
cargo test --locked -p kxed-example-custom-tcp-framer
```

用例覆盖 partial read、一次 read 多帧，以及从已扫描前缀之后续扫。

## 相关教程

- [配置教程](../../docs/guide/08-config.md)：`server.tcp.listeners.<name>.bind` 一行
- [SPEC 第 6.1 节](../../docs/SPEC.md#61-业务-tcp)：业务 TCP 的合同
- [DESIGN 第 7 节](../../docs/DESIGN.md#7-业务-tcp-实现)：自定义 codec 的写入路径
