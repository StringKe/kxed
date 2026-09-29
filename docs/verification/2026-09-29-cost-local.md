# 2026-09-29 本机进程成本

`kxed-surfaces S20` 在 `f7bec0c8` 上 PASS。kxed 从 `main` 入口到监听就绪的中位数是 202.8ms，axum 对照是 0.30ms。差值几乎全部来自 Prometheus recorder 构造时的 `quanta` 时钟校准，该校准在 Apple Silicon 上跑满 200ms 上限，已记为 B639。

空闲 RSS 为 5.9MiB，对照为 3.2MiB。每条空闲 WebSocket 连接占 139KiB，对照为 130KiB。10 个进程同时启动时，就绪时间与内存都没有互相放大。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `f7bec0c8bc1ad95770dbc3f505598d8293faa07c` |
| binary | `target/release/kxed-surfaces`，SHA-256 `d84e932c37663474d16da4de11990095657024e401bf576eff6c374646b157cc` |
| 工具链 | rustc 1.98.0 |
| 主机 | macOS 27.0，Apple M5 Max，18 核，128 GiB |
| 放置 | `KXED_BENCH_LAUNCHER=local` |

## 命令

```bash
cargo build --locked --release -p kxed-bench --bin kxed-surfaces
KXED_BENCH_LAUNCHER=local target/release/kxed-surfaces S20
```

`2026-09-29T00:11Z` 前后运行，退出码 0，输出 `SURFACES PASS`，日志中没有 ERROR。

## 结果

| 项 | kxed | axum |
| --- | --- | --- |
| `main` 到就绪，5 次中位数 | 202.81ms | 0.30ms |
| spawn 到就绪中位数 | 206.12ms | 3.92ms |
| 空闲 RSS | 6,144,504 B | 3,359,224 B |
| 空闲描述符 | 15 | 11 |
| 空闲 10s CPU 占比 | 0.55% | 0.0041% |
| 1000 条空闲 WebSocket 时的描述符 | 1015 | 1011 |
| 每条空闲 WebSocket 的 RSS 增量 | 142,492 B | 133,169 B |
| 10 进程同时启动，就绪中位数 | 205.52ms | 0.88ms |
| 10 进程 RSS 总和 | 61,969,688 B | 33,510,440 B |
| 总和 ÷ (10 × 单进程空闲 RSS) | 1.009 | 0.998 |

kxed 的 5 次就绪依次为 207.4、203.4、202.8、202.7 与 202.8ms。提交前、只差 rustfmt 排版的同一代码还运行过两次，就绪中位数分别为 202.81ms 与 202.80ms，每连接内存与本次相同。

## 启动耗时分解

带 `RUST_LOG=debug` 启动一次 kxed 模式：Fabric 在入口后约 20ms 就绪，`RuntimeViewPlugin` 的 start 阶段占 200.1ms，其余 plugin 的 start 与 ready 合计不到 2ms。在 `compose_runtime` 前后加临时计时，测得该函数耗时 204ms，计时代码已撤销。

`compose_runtime` 通过 `PrometheusBuilder::install_recorder` 安装全局 recorder。exporter 0.18.3 在构造时调用 `quanta::Clock::new()`。在 aarch64 上，quanta 0.12.6 认为硬件计数器总是可用，于是做一次全局校准。校准 busy-spin 直到误差收敛或达到 `MAXIMUM_CAL_TIME_NS`（200ms）。本机计数器频率为 24MHz，误差达不到收敛条件，每次都跑满 200ms。这段 spin 发生在 tokio worker 上。exporter 接受自定义 clock 的 `build_with_clock` 是 `pub(crate)`，公开 API 无法跳过校准。Linux x86_64 与 Graviton 上的耗时由 AWS 记录中的 S20 给出。

## 构建成本

在空目录 `CARGO_TARGET_DIR=target/cost-probe` 中构建 `kxed-example-hello` 的 release，没有配置 `RUSTC_WRAPPER`。

| 项 | 值 |
| --- | --- |
| 冷编译 | 245 个 crate，29.70s |
| touch `examples/hello/src/main.rs` 后重编 | 1.17s |
| `kxed-example-hello` 大小 | 18,441,968 B |
