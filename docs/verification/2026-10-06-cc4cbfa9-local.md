# 2026-10-06 本机 cc4cbfa9 S16 回退二分

在本机对 S16 Livecell 事件往返做同机二分，定位 [2026-10-02 AWS 记录](2026-10-02-aws-cb9c.md#s16-n1-低于下限) 中 S16 N=1 低于下限的来源；修复提交为 `cc4cbfa9`。分析与归因见 [benchmark ANALYSIS](#归因s16-livecell-事件往返的回退)。运行时间为 2026-10-06 17:07 起（本机 +04 时区）。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 修复 | `cc4cbfa9`（`perf(livecell)`），父提交为 `4a0a9df6` |
| 主机 | macOS 27.0.1，arm64，Apple M5 Max，18 逻辑核，128 GiB 内存 |
| 工具链 | rustc 1.98.1（48a229cea 2026-09-01）构建 `4a0a9df6` 与 `cc4cbfa9`；`ae498eca` 之前的 revision 按各自 `rust-toolchain.toml` 用 1.98.0 构建 |
| 主机负载 | 其他会话同时在本机与 OrbStack VM 里构建和测试，1 分钟 load average 在 7 到 97 之间变化；各次运行的开跑负载列在对应表里 |
| 放置 | 全部为本机放置 |

每个被测 revision 在 scratchpad 建只读 worktree，用各自独立的 `CARGO_TARGET_DIR` 执行 `cargo build --locked --release -p kxed-bench --bin kxed-surfaces`。`18f73438` 提交的 `Cargo.lock` 缺少 `symlink` 与 `tracing-appender` 两项，`--locked` 构建失败，这一个 revision 改用 `cargo build --offline --release` 构建，只在临时 worktree 里补齐了锁文件。

| 代码 | 标记 | `kxed-surfaces` SHA-256 |
| --- | --- | --- |
| `bcbec996` | base | `5514fa9a37e710f403bdf87f497f94d47fda16fcef84368c92b4cd0cfbb9847f` |
| `472c44df`（`a1df8e2a^`） | c1a | `78a74598c36987dadcdf32cb730273c36e69fa2a07e470fd3f91154486c08770` |
| `a1df8e2a` | c1b | `6bdf8ee80da267cf19754ede5ce69fb10e83b7eca5dfe21ca1cf9a4c3e65521a` |
| `8c9c180b`（`359ec3ea^`） | c2a | `0a939d86db952aae9e3b56dd53dce0f3f60dde10aa05a1e2ae95dbae44ec1a9a` |
| `359ec3ea` | c2b | `79f9c3a6ff08771103f0e665e530be27a4900c9d730e9b54f022fc7ecb380c11` |
| `e07745e2` | d1 | `0877e2cb4dad4d66bfdd47c24688d54cf607440199318b06c97e271a66be7498` |
| `ef1a5ed0` | d2 | `e9a81b6ad2c13b6db71f9197b66b7864469991a87115e9dc52a2e3c32308e419` |
| `df44e3bc` | d3 | `a318ca5d56f83be98510eebbac296a6bb86ffe323865bd30bb7d82610f97d374` |
| `f9ab4734`（`041fce6d^`） | c3a | `9d92e72420129f4ec515cab78f8330575d031f36dc6c2bd23f31b0ea6a978dcf` |
| `041fce6d` | c3b | `1ccca69da9f2d0203bdce85708664fc6e2b2a9e6dc6b2eb0bf5c3de12713c5b1` |
| `03319be9`（`18f73438^`） | pre | `222a137e3f388152d5659f994cd417f9d5789bf1f03256533e246e838f1d069a` |
| `18f73438` | ack | `41fb21625dfa467669d5224cb46d4af552d0f7b0e0083edadcdcb0a522f9e197` |
| `43d95048` | shared | `7145c266ab965f7724da8065ce539345bdafd2370c31d67ab1e9f8dd05fc35e9` |
| `579b769d` | notify | `50e5be071f43fbb74deb860e1629b57728491f66c3a8a6f4991da1e6fb2f8f0a` |
| `4a0a9df6` | orig | `e60a7d99d0dca685c25a253ae2c3759c4e794824d1eccdd77e384ddfa4268b15` |
| `cc4cbfa9` | fix | 由 `cc4cbfa9` 加上尚未提交的 S16 预算代码构建，预算常量当时为占位值，只影响判定输出；该 binary 随后被 perf-smoke 重新构建覆盖，SHA-256 没有保留 |

## S16 吞吐交替运行

命令 `KXED_SURFACES_N=1 KXED_BENCH_LAUNCHER=local kxed-surfaces S16`，每次 3 个 3s 窗口，按 revision 交替运行 3 轮。下表是每次的 `SURFACE_SUMMARY` 中位数（ops/s）与开跑时的 1 分钟负载。

第一次（17:24 至 17:44）：

| 轮 | base | pre | ack | shared | notify | orig |
| ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1 | 96,431（7.96） | 81,561（7.84） | 84,670（10.52） | 86,726（9.76） | 86,299（11.00） | 86,706（10.51） |
| 2 | 96,165（11.95） | 85,177（16.61） | 85,193（14.09） | 78,860（12.96） | 74,512（13.91） | 75,043（14.31） |
| 3 | 82,398（13.41） | 83,082（16.27） | 82,053（13.92） | 81,966（11.24） | 79,133（11.34） | 82,821（11.58） |
| 中位数 | 96,165 | 83,082 | 84,670 | 81,966 | 79,133 | 82,821 |

base 第 3 轮退出码 1，原因是过载阶段的恢复吞吐 49,733/s 低于容量的 80%（`SURFACE_FAIL S16 overload`），三个吞吐窗口没有错误与拒绝。每事件回执在全部运行中为 326 至 327 字节。

第二次（17:53 至 18:23）覆盖 base 到 pre 之间的 6 个点，开跑负载从 8.76 升到 37.83，后两轮同一 binary 的窗口之间相差到 2 倍，吞吐不作结论，只用于下文的 CPU 对照。修复后的配对运行（19:34 至 19:41）开跑负载 9.13，随后升到 34：

| 轮 | base | orig | fix |
| ---: | ---: | ---: | ---: |
| 1 | 77,753（9.13） | 87,636（17.31） | 84,752（12.22） |
| 2 | 72,668（15.64） | 53,897（14.81） | 56,437（29.76） |
| 3 | 59,991（28.12） | 51,052（32.87） | 58,956（33.54） |

各轮负载不同，这组数据给不出可信的配对比值，fix 与 base 的吞吐比为 UNKNOWN。base 第 3 轮退出码 1，原因同上。

## 每操作指令数

吞吐受负载干扰后，改用与负载基本无关的口径：S16 worker 直接运行（`KXED_SURFACE_JOB` 指定 16 条客户端、300ms warmup、5000ms 窗口），`/usr/bin/time -l` 给出进程退休指令数，除以窗口内完成数。指令数含启动与 warmup，各 revision 口径相同。19:42 至 19:47 按 revision 交替 3 轮，开跑负载 24.8 至 41.6。单位为千条每操作：

| 代码 | 第 1 轮 | 第 2 轮 | 第 3 轮 | 中位数 |
| --- | ---: | ---: | ---: | ---: |
| base | 294.1 | 292.8 | 294.0 | 294.0 |
| c1a | 286.9 | 293.4 | 290.9 | 290.9 |
| c1b | 309.8 | 322.0 | 314.9 | 314.9 |
| c2a | 328.4 | 335.9 | 332.6 | 332.6 |
| c2b | 351.6 | 352.4 | 345.7 | 351.6 |
| d1 | 350.7 | 354.0 | 353.5 | 353.5 |
| d2 | 366.8 | 359.3 | 359.3 | 359.3 |
| d3 | 377.0 | 388.2 | 379.2 | 379.2 |
| c3a | 382.7 | 391.5 | 390.6 | 390.6 |
| c3b | 380.9 | 388.4 | 385.1 | 385.1 |
| pre | 397.7 | 398.3 | 396.0 | 397.7 |
| ack | 389.0 | 389.2 | 396.0 | 389.2 |
| shared | 394.0 | 394.5 | 392.7 | 394.0 |
| notify | 401.0 | 397.6 | 394.4 | 397.6 |
| orig | 359.6 | 350.6 | 347.8 | 350.6 |
| fix | 320.8 | 326.9 | 322.8 | 322.8 |

同一 revision 3 轮之间相差不超过 3%。fix 比 orig 少 7.9%，比 base 多 9.8%。

每操作进程 CPU（`cpu_seconds` 除以窗口完成数）在负载升高时反而下降：worker 线程抢不到 CPU 时空转减少。第一次交替运行的 9 个窗口中位数为 base 56.4µs、pre 86.6µs、ack 87.0µs、shared 87.0µs、notify 88.1µs、orig 71.1µs，与指令数的排序一致。

## 采样

`4a0a9df6` 与 `bcbec996` 的 S16 worker 各跑 12s，用 macOS `sample` 在第 3s 起采 8s，按函数比较的是 `sample` 的栈顶汇总；同时用 `samply 0.13.1` 各录了一份 profile，没有用于按函数统计。采样时负载约 45 到 70。

| 项 | `bcbec996` | `4a0a9df6` | `cc4cbfa9` |
| --- | ---: | ---: | ---: |
| 活跃样本（去掉 `__psynch_cvwait`、`semaphore_wait_trap`、`kevent` 等等待类） | 5,610 | 6,328；第二次 5,398 | 4,642 |
| `swtch_pri`（parking_lot `lock_slow` 后的 `cthread_yield`）占活跃样本 | 0% | 9.1%；第二次 4.9% | 4.9% |
| `_platform_memmove` 占活跃样本 | 2.3% | 9.0%；第二次 9.7% | 5.8% |

`4a0a9df6` 的 `swtch_pri` 全部位于 `kxed_core::plugin::task_group` 的 `PluginTasks::detachable` 与 `finish_task` 之下。`cc4cbfa9` 与 `4a0a9df6` 的第二次采样在同一时段先后运行，窗口完成数分别为 454,720 与 465,563。

## 归因：S16 Livecell 事件往返的回退

本节由原性能分析文档与已知问题的 `livecell-s16-residual-cost` 细节并入，数据见上文各表。

AWS `cb9cede9` 的 S16 N=1 低于下限，当时怀疑的是 `18f73438`（WS 命令接收确认帧）、`43d95048`（推送通道字节预算与共享载荷）与 `579b769d`（通知渲染移出 sessions 锁）。本机二分的结论是这三个提交都不在 S16 的每事件路径上，回退来自更早的命令执行面与 WebSocket 读泵改动。

- 确认帧只在 connect 帧的 payload 带 `ack: true` 时才发送。浏览器 runtime 会带上这个字段，S16 驱动的 connect payload 是 `{}`，所以 S16 每个事件仍只有一次写出，确认帧不在计时路径里。确认帧必须早于 handler 执行写出，浏览器的命令期限据此区分半开 socket 与慢 handler，因此不能并入随后的 morph 回执。
- `43d95048` 只改推送路径，S16 不产生推送；`579b769d` 改的是每条连接一次的 connect，以及导航时传入的期限参数。

二分以每操作退休指令数为主，各点相对上一点的差（千条每操作）：`a1df8e2a` +24、`359ec3ea^` +18、`359ec3ea` +19、`ef1a5ed0` +6、`df44e3bc` +20、`041fce6d^` +12、`18f73438^` +13、`4a0a9df6` -47、`cc4cbfa9` -28，其余各点在 ±9 内。

- `a1df8e2a` 让 WS 命令在 `tokio::spawn` 出的独立 task 里执行，调用方 await 它的 JoinHandle，每个事件多一次 task 创建与跨 task 唤醒。
- `359ec3ea` 让连接 owner 驱动读泵，入站帧经一条容量为 1 的 mpsc 交给 handler，每帧多一次 channel 往返与唤醒。
- `df44e3bc` 把 Remount 等写命令也登记进 task group，`ef1a5ed0` 给每条命令加了页锁与执行两个 `tokio::time::timeout`。
- `df44e3bc..041fce6d^` 与 `041fce6d..18f73438^` 两段各多约 12k，区间内与 S16 路径直接相关的提交没有找到，可能来自 binary 布局，归因为 UNKNOWN。
- `18f73438`、`43d95048`、`579b769d` 三步的差在 ±9k 内，与 3 次运行的波动同量级。
- `579b769d..4a0a9df6` 下降 47k，主要来自 `7c14d89b`：写命令改用 `PluginTasks::detachable` 在调用方 task 里执行，只在调用方离开时才转交 task group。

`4a0a9df6` 的采样中 `swtch_pri` 来自 task group 每个事件两次取 `TaskGroup.state` 的 parking_lot 锁，`_platform_memmove` 来自命令 future 按值经过 `catch_unwind`、tracing span 与 `detachable` 时的整块拷贝。`cc4cbfa9` 在 plugin 内消除了两处：命令 future 在创建时装箱，之后各层只搬一个指针；WS 入站的每条命令帧原来都先按探活帧做一次整帧 JSON 反序列化（`a62da427` 引入），现在先查 `"$kxed"` 键名，不含时直接跳过。线格式与浏览器 runtime 没有变化。修复后每操作指令数比 `4a0a9df6` 少 8%，仍比 `bcbec996` 多 9.8%。剩余部分的归属：

| 来源 | 位置 | 估计 | 结论 |
| --- | --- | --- | --- |
| task group 每事件两次加锁、HashMap 插入删除与并发下的锁让出 | `crates/core/src/plugin/task_group/` | 本机约 5% 的活跃样本在锁让出上；AWS 1 vCPU 上约 1.3% | 功能补齐（`df44e3bc`）：写命令登记进 task group，drain 才能等到调用方中途离开后转交的命令跑完，不截断已写 store 的副作用。准入必须与登记在同一把锁内，否则 `request_stop` 之后仍可能插入晚到的 task；保留 |
| 读泵的每帧 mpsc 往返 | `crates/core/src/transport/ws/pump.rs` | 本机约 +19k 条每操作；AWS 约 0.6% | 功能补齐（`359ec3ea`）：tungstenite 只在读 socket 时写出 pong 与 close 回复，读泵由连接 owner 驱动，只推送不读取的 handler 也能应答 ping 与 close；mpsc 容量 1 同时承担背压，保留 |
| 两个命令期限的 timeout 包装与 engine 内部的 future 拷贝 | `plugins/livecell/engine/src/runtime/dispatch/` | 本机约 +6k 条每操作，engine 内 memmove 仍占约 3% | 功能补齐（`ef1a5ed0`），期限已合并为一个截止时刻；等锁超时只拒绝等锁者，执行超时要摘除 page，两层 timeout 保留。合并前后本机 S16 `cpu_us_per_op` 各跑一次为 58.13µs 与 56.98µs，差距在噪声内；AWS 数字 UNKNOWN |
| 响应侧的重复计长、成功路径的整份校验与去重环的整条响应克隆 | `plugins/livecell/engine/src/runtime/dispatch/mod.rs`、`plugins/livecell/engine/src/runtime/budget.rs` | AWS 约 2.2% 与 2.6% | 已改：每事件只编码一次，去重环与返回值共享同一个 `Arc<ServerMessage>`，`LivecellRuntime::handle_decoded` 把这份字节交给宿主发送 |
| 请求侧解码后的第二次字段校验与两次计长 | `plugins/livecell/engine/src/protocol/client.rs`、`plugins/livecell/engine/src/runtime/dispatch/mod.rs` | 未单列 | 已改：`LivecellRuntime::decode_command` 校验一次并记下原始字节长度，HTTP、WebSocket 与跨节点转发都走这条路径 |
| 未定位的两段 | `df44e3bc..18f73438^` | 约 +25k 条每操作 | UNKNOWN |

每事件 ack 帧不在这张表里：S16 驱动不请求确认帧，它不在 S16 的计时路径上。吞吐对照只能在负载低时比较：第一次二分在 load 8 至 17 下运行，`bcbec996` 3 次中位数为 96,165/s，`4a0a9df6` 为 82,821/s，比值 0.86；修复后的配对测量各轮负载不同，「`cc4cbfa9` 不低于 `bcbec996` 的 0.95 倍」为 UNKNOWN。按每操作指令数折算的比值约为 0.91，前提是两者 IPC 相同、吞吐受 CPU 限制。每事件回执在全部 revision 上都是 326 至 327 字节，没有变化。AWS 上的 profile 与之后的复测见 [2026-10-08 AWS S4 与 S16 profile](2026-10-08-aws-s4-s16-profile.md#归因s16-的-aws-剩余差距)。
