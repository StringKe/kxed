# Custom TCP framer

这个 backend 使用 `App::tcp_framer` 把业务 TCP 协议替换为 newline-delimited framing，HTTP、runtime、Presence 和退出路径仍与其他 kxed 应用相同。这个普通示例选择只依赖便利 facade crate `kxed`，不限制其他应用直接组合 capability 或 plugin crates。

```bash
cargo run --locked -p kxed-example-custom-tcp-framer
printf 'hello\n' | nc 127.0.0.1 9443
```

`TcpFramer::decoder` 为每条连接创建一个 `TcpDecoder`。示例的 `NewlineDecoder` 记住已扫描过的前缀，partial read 之后只扫描新到的字节，同时支持一次 read 中的多个 frame；`max_frame_len` 限制不完整 wire frame 的内存。解码后的 payload 与默认 framer 一样最大为 `MAX_TCP_PAYLOAD`，即 65536 bytes。`encode` 必须追加恰好一个完整 wire frame，并拒绝协议自身无法表示的 payload。
