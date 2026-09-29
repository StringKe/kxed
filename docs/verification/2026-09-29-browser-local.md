# 2026-09-29 本机 browser runtime

`kxed-browser` 在 `2ea088fd` 上 PASS。3000 次点击全部得到预期计数，没有 `livecell:error`。点击到 DOM 变化的 p50 为 9.7ms，p99 为 18.5ms。其中 morph 本身的 p50 只有 0.2ms，同一页面的 WebSocket echo 往返 p50 为 0.1ms。其余时间是 runtime 把 morph 对齐到下一个动画帧的等待。

冷缓存首次加载在 28.7ms 时完成 `livecell:connected`，热缓存为 11 到 14ms。runtime.js 为 95,218 B，未压缩传输。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `2ea088fd` |
| binary | `target/release/kxed-browser`，SHA-256 `e6737039f309f98ea9e33eded6a2f87336b6a0a33cfbb8f433cc8783b8127f80` |
| 浏览器 | Chrome/154.0.8037.58，`--headless=new`，每次运行使用新的临时 profile |
| 主机 | macOS 27.0，Apple M5 Max，18 核，128 GiB |

## 命令

```bash
cargo build --locked --release -p kxed-bench --bin kxed-browser
target/release/kxed-browser
```

`2026-09-29T00:27:02Z` 开始，退出码 0，输出 `BROWSER PASS`，日志中没有 ERROR。

## 结果

每次加载执行 50 次预热和 1000 次计量点击，共 3 次加载。Chrome 的 `performance.now()` 分辨率为 0.1ms，echo 的数值已经贴近这个下限。

| 项 | p50 | p99 | p999 | max |
| --- | --- | --- | --- | --- |
| 点击到 DOM 变化 | 9.7ms | 18.5ms | 19.1ms | 20.0ms |
| morph（`kxed:morph.updating` 到 `updated`） | 0.2ms | 0.4ms | 0.5ms | 0.6ms |
| WebSocket echo 64B 往返 | 0.1ms | 0.2ms | 0.3ms | 0.3ms |

| 加载 | `livecell:connected` | DOMContentLoaded | runtime.js 传输字节 |
| --- | --- | --- | --- |
| 1（冷缓存） | 28.7ms | 25.4ms | 95,518 |
| 2 | 14.0ms | 9.3ms | 0（缓存） |
| 3 | 11.3ms | 8.8ms | 0（缓存） |

runtime.js 的压缩体积由本机命令离线计算：gzip -9 为 28,124 B，zstd -19 为 26,154 B，brotli 为 24,638 B。框架本身不压缩响应，仓库内 Caddy 部署配置以 `encode zstd gzip` 在反向代理层压缩。页面另外加载的 vendor IIFE 为 `alpine.min.js` 44,659 B 与 `alpine-morph.min.js` 3,965 B。

## 延迟构成

第一版探针在上一次 morph 完成后立即点击，结果 p50 为 16.6ms，3000 个样本都落在 16.6 到 18.7ms 之间。临时给 WebSocket 的 send 和 message 打时间戳后，单次拆分如下：点击后 0.2ms 发出命令，0.6ms 收到回执，16.6ms 时 DOM 变化。

原因是 `KxedEffects.commitMorphs` 经 `KxedFrameScheduler` 在 `requestAnimationFrame` 中提交 morph，同一帧内的多个 morph 合并执行一次。上一次 morph 刚在帧开头完成，紧接着的点击在 0.6ms 后收到回执，要等将近一整帧才能提交，于是探针与帧相位锁定。现行探针在每次点击前随机等待 0 到 17ms，点击均匀分布在帧内各个相位，DOM 延迟的中位数因此落在约半帧。

这是 runtime 的设计取舍，不是缺陷。有 vsync 时浏览器只在帧边界绘制，回执到达后立即写 DOM 也要等到同一帧才可见。因此在帧内提交不会推迟用户看到变化的时间，同时避免一帧内多次 layout。页面隐藏时 rAF 暂停，scheduler 改用 microtask 提交，不会积压。
