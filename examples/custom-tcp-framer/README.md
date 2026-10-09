# Custom TCP framer

这个 backend 用 `App::tcp("lines", TcpService::new(echo).codec(..))` 注册一个名为 `lines` 的业务 TCP 监听，把分帧换成 newline-delimited 协议；HTTP、runtime、Presence 和退出路径与其他 kxed 应用相同。这个普通示例只依赖便利 facade crate `kxed`，不限制其他应用直接组合 capability 或 plugin crates。

```bash
cargo run --locked -p kxed-example-custom-tcp-framer
printf 'hello\n' | nc 127.0.0.1 9443
```

监听地址取 `server.tcp.listeners.lines.bind`，缺省沿用 `server.tcp.bind`（`127.0.0.1:9443`），环境变量写 `KXED__SERVER__TCP__LISTENERS__LINES__BIND`。

`TcpService::codec` 接收一个工厂，每条连接各建一个实现 `kxed::net::codec::Decoder` 与 `Encoder<Bytes>` 的 codec，这两个 trait 是 tokio-util codec 的再导出。示例的 `NewlineCodec` 记住已扫描过的前缀，partial read 之后只扫描新到的字节，同时支持一次 read 中的多个 frame；`max_frame_len` 限制不完整 wire frame 占用的内存。解码后的 payload 与默认分帧一样最大为 `kxed::limits::MAX_TCP_PAYLOAD`，即 65536 bytes，超出时返回 `Reject::TooLarge`。`encode` 必须追加恰好一个完整 wire frame，并拒绝协议自身无法表示的 payload，例如含换行的内容。
