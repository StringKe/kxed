# custom-tcp-framer

演示基于按行分帧协议的自定义业务 TCP 回显服务，解决原始字节流半包粘包切分、未闭合帧内存防爆以及与 HTTP 服务共用停机治理的问题。

## 核心看点

- 通过 `App::tcp("lines", TcpService::new(echo).with_codec(..))` 注册具名 TCP 监听，与公网 HTTP 共用连接限额、Presence 索引和优雅停机流程，合同见 [SPEC 第 6.1 节](../../docs/SPEC.md#61-业务-tcp)。
- 实现 `kxed::net::codec::{Decoder, Encoder}` 构建每连接独立的 `NewlineCodec`，增量扫描分片字节并在单次读取中拆出多条完整行。
- 使用 `with_max_frame_len` 将未闭合帧缓冲限制在 `65536` 字节以内，超限立即返回 `Reject::TooLarge` 断开恶意长连接，写路径细节见 [DESIGN 第 7 节](../../docs/DESIGN.md#7-业务-tcp-实现)。

## 本地运行

在仓库根目录启动服务，HTTP 默认监听 `127.0.0.1:8080`，具名 TCP `lines` 默认监听 `127.0.0.1:9443`（可用 `KXED__SERVER__TCP__LISTENERS__LINES__BIND` 覆盖，见 [配置教程](../../docs/guide/03-config.md)）：

```bash
cargo run --locked -p kxed-example-custom-tcp-framer
```

## 验证请求

另开终端用 `nc` 一次性发送两行粘连文本，服务端按换行切帧后逐条回显：

```bash
printf 'hello\nworld\n' | nc 127.0.0.1 9443
```

预期输出：

```console
hello
world
```

运行分帧单元测试（验证半包续扫、单次读取多帧与超长帧拒绝）：

```bash
cargo test --locked -p kxed-example-custom-tcp-framer
```

## 关键源码

| 文件 | 职责 |
| --- | --- |
| [Cargo.toml](Cargo.toml) | `kxed` 依赖声明 |
| [src/main.rs](src/main.rs) | `NewlineCodec` 编解码实现、TCP 回显处理函数、App 装配与分帧单测 |
