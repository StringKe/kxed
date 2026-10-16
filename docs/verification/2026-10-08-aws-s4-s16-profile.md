# 2026-10-08 AWS 1 vCPU 上 S4 与 S16 的 profile 与修复

`ca70bcb7` 在 AWS 参考环境上 S4 N=1 为 22,502/s（下限 32,000/s），S16 N=1 为 17,699/s（下限 21,000/s）。本记录在一台 c7gd.medium 测试机上同机交替运行 `cb9cede9`、`ca70bcb7` 与修复后的 binary，用 PMU 计数与 `perf record` 定位 S4 的下降，并给出修复前后的数字。

分支提交与 main 提交对照：`c913f744` -> `88ed7a11`、`090c4331` -> `d48d3375`、`a5f6c6bb` -> `5ee01122`。

## 结论

- S4 的下降分两层。第一层是每请求多约 17k 条用户态指令，这是 1 vCPU 容器里复现出的约 12%。第二层只在 Graviton3 上出现：每请求经过的代码变多，L1i、iTLB 与 L2 缺失上升，前端停顿从约 36k 周期涨到约 65k 周期，内核在指令数不变的情况下周期多约 40%。AWS 比容器多出的每请求约 10us 来自这一层。
- 修复后 S4 每请求指令数降到 131k，低于 `cb9cede9` 的 148k；吞吐是 `cb9cede9` 的 0.90 至 0.99 倍，`ca70bcb7` 的 1.27 倍以上。ssh 放置下的 32,000/s 判定为 UNKNOWN。
- S16 修复后为 19,284/s，是 `ca70bcb7` 的 1.10 倍、`cb9cede9` 的 1.05 倍，仍低于 21,000/s（FAIL）。

| 项 | 结果 |
| --- | --- |
| S4 根因定位 | PASS，见「S4 PMU 对照」 |
| S4 N=1，本机放置 7 轮交替 | 修复后中位数 29,324/s，`cb9cede9` 32,569/s，`ca70bcb7` 23,019/s |
| S4 N=1 下限（ssh 放置） | UNKNOWN：本次只有本机放置；同一 binary 相邻几分钟的吞吐相差约 10%，32,000/s 落在这个波动范围内。解除条件是用修复后的 binary 运行 `run.sh multi ... surfaces S4` |
| S16 N=1 下限 | FAIL：19,284/s，低于 21,000/s |

## 环境

| 项 | 内容 |
| --- | --- |
| 测试机 | AWS c7gd.medium，1 vCPU（Graviton3，L1i 64 KiB，L2 1 MiB），内网 10.50.0.11，Amazon Linux 2023，perf 6.1.186 |
| 构建 | 控制机 10.50.0.10 上以镜像 `kxed-al2023-build:e386` 新建的容器，复用 `kxed-al2023-target-cb9c` 与 `kxed-al2023-cargo-cb9c` 缓存卷；`cargo build --release --locked -p kxed-bench --bin kxed-surfaces`，修复版与 `ca70bcb7` 一样在 `/work` 下构建 |
| profile 构建 | 另建构建目录，`RUSTFLAGS='-C force-frame-pointers=yes'`、`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`，只用于调用栈，不参与吞吐对照 |
| 放置 | 本机放置，worker 进程内 16 个客户端，测试机上没有其他负载 |

## Binary

| 名称 | 代码 | SHA-256 |
| --- | --- | --- |
| cb9c | `cb9cede9`，rustc 1.98.0 | `4c5458d6a344215413479d2d893ed7c097f0ffffa2d6df6a111a08fc3fcba476` |
| ca70 | `ca70bcb7`，rustc 1.98.1 | `5a16a4fdc80c0d36c1a5428f43c7b901328791af44883ca670bb96ab795080d3` |
| cb9c-1.98.1 | `cb9cede9`，`RUSTUP_TOOLCHAIN=1.98.1` | `c5dec38143e108dd97c04872ce444a87e327db9dd90bba3d3c7cbde62d77cfee` |
| lto-ca70 | `ca70bcb7`，`CARGO_PROFILE_RELEASE_LTO=fat`、`CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1`，只用于诊断 | `84e89971e87e27df166e11bf0c7b89ac22d812d15c404a3bbdb03ee331ab751e` |
| fix2 | `c913f744` 加 WebSocket 读缓冲改动 | `ad7ede184168db72a948d00a5afc0410c12d2ff5c00f8b5ddcf50960ddf9f36b` |
| fix3 | fix2 加 `090c4331` | `1d44760280b993460bf9ea0628f205193cc7d0694b61b4abe01d5516271f73e4` |
| fix4 | `a5f6c6bb`（分支 `s4fix` 的全部代码改动） | `99a58225ad577f0b12512de0ae523be790fd3199380f04bfa40100c92dc911f5` |

## 命令

吞吐对照每次运行一个完整的 `kxed-surfaces`，按 binary 交替：

```bash
KXED_BENCH_LAUNCHER=local KXED_SURFACES_N=1 KXED_SURFACES_REPS=1 KXED_SURFACES_SECS=3 ./kxed-surfaces S4
KXED_BENCH_LAUNCHER=local KXED_SURFACES_N=1 KXED_SURFACES_REPS=1 KXED_SURFACES_SECS=3 ./kxed-surfaces S16
```

PMU 计数直接运行单个 worker（`KXED_SURFACE_JOB` 为 `{"surface":"S4","mode":"kxed","clients":16,"rate":null,"warmup_ms":300,"window_ms":3000,"start_ms":<当前 epoch ms + 1500>}`），整个进程计数后除以窗口内完成数：

```bash
sudo -E perf stat -x, -e cycles,instructions,stall_frontend,stall_backend,l1i_cache_refill,l2d_cache_refill ./kxed-surfaces
sudo -E perf stat -x, -e l2d_cache_refill_rd,l1i_tlb_refill,itlb_walk,dtlb_walk ./kxed-surfaces
sudo -E perf stat -x, -e cycles:u,cycles:k,l2d_cache_refill:u,l2d_cache_refill:k,l1i_cache_refill:u,l1i_cache_refill:k ./kxed-surfaces
```

每组事件不超过 6 个，避免计数器复用。分配次数用 `perf probe -x /lib64/libc.so.6 -a 'malloc=__libc_malloc'` 计数，大块分配用 `-a 'mallocsz=__libc_malloc size=%x0:u64'` 加 `--filter 'size >= 1000'` 记录调用栈。热点按 `perf record -e <事件> -c 20011` 的样本数除以完成数，比较两个 binary 每千次操作的样本差。

## S4 PMU 对照

S4 kxed 模式每请求的计数，两轮各一个值：

| 计数 | cb9c | ca70 |
| --- | ---: | ---: |
| 周期 | 85.8k / 84.5k | 121.0k / 123.2k |
| 指令 | 146.2k / 146.3k | 163.3k / 164.0k |
| stall_frontend | 36.4k / 34.9k | 65.0k / 66.7k |
| stall_backend | 7.7k / 7.8k | 7.7k / 7.8k |
| l1i_cache_refill | 8.0k / 7.9k | 10.1k / 10.3k |
| l1i_tlb_refill | 232 / 235 | 507 / 517 |
| l2d_cache_refill | 419 / 400 | 754 / 804 |
| 用户态周期 | 60.5k / 64.0k | 81.7k / 89.4k |
| 内核周期 | 24.4k / 27.0k | 34.1k / 36.1k |

内核每请求的指令数两边都是约 32k，系统调用都是 4.4 次。周期差的八成是前端停顿，后端停顿不变。

三个对照排除了其他解释：

| 对照 | 周期 / 请求 | 结论 |
| --- | ---: | --- |
| cb9c-1.98.1 | 80.8k / 83.3k | 编译器版本不是原因 |
| lto-ca70 | 108.5k / 108.7k | fat LTO 只收回约 11%，代码布局不是主因 |
| fix3 | 85.9k 至 96.0k，指令 131k | 指令数已低于 cb9c，前端停顿仍多约 5k |

同一面的三种模式（cycles / 请求）：plain 为 cb9c 33.2k、ca70 38.3k；jwt 为 70.0k 与 89.2k，jwt 减 plain 的指令两边都是 57k，周期多 14k。认证链本身的指令数没有变，变慢来自每请求总代码量变大后的缓存缺失。1 vCPU 容器跑在 Apple M 系列上，L1i 为 192 KiB、L2 远大于 1 MiB，所以看不到这一层。

## S4 每请求分配

| 模式 | cb9c | ca70 | fix3 |
| --- | ---: | ---: | ---: |
| kxed | 178 | 205 | 119 |
| jwt | 81 | 94 | 79 |
| plain | 35 | 44 | 38 |

`ca70bcb7` 的 malloc 调用栈里每请求有两类可去掉的分配：

- `Route::layer`、`MethodRouter::layer` 的闭包与 `axum::boxed::Map::into_route` 每请求执行一次。`serve` 把未经 `with_state` 的 `Router` 直接当作 service，axum 对 `BoxedHandler` 端点在每个请求里重新转换成 `Route` 并重放全部 layer，`SessionManagerLayer::clone` 每请求 4 次分配。`cb9cede9` 的 `serve` 同样没有 `with_state`，这一项对两边都成立，不是回退来源。
- 每请求 5 个 1 KiB 以上的分配：`authenticate`、`authorize`、`unavailable_as_503`、`deliver_rotated_id` 四个 `from_fn` 的 future 分别为 2,800、2,448、1,264、1,152 字节，`SessionManager` 的 future 为 1,184 字节。largebin 大小的请求会触发 glibc 的 `malloc_consolidate`。每个 `from_fn` 还要克隆一次下游 `Route`、装箱一次 `Next`。

## 修复

| 提交 | 改动 |
| --- | --- |
| `c913f744` | `serve` 在 accept 循环前对 `Router` 调用 `with_state(())`，handler 只转换一次 |
| `090c4331` | session 的 `unavailable_as_503`、`restore_status` 与 `deliver_rotated_id` 改为两个手写 tower Service，与 `SessionManagerLayer` 合成一个 layer；auth 的 `authenticate` 与 authz 的 `authorize` 改为手写 Service。行为、状态码、指标与 task-local 作用域不变 |
| `a5f6c6bb` | WebSocket 升级的 `read_buffer_size` 设为 8 KiB；`LivecellRuntime::encode_response` 只序列化一次；`ClientMessage::validate_with_limits` 只计数编码长度，不分配 |
| `08975b60` | `fuzz/Cargo.lock` 补上 auth 新增的 `tower` 依赖 |

## S4 修复前后

完整 `kxed-surfaces S4`，kxed 模式，单位 /s：

| 轮次 | cb9c | ca70 | 修复版 |
| --- | ---: | ---: | ---: |
| fix3 第 1 至 3 轮 | 32,754 / 32,243 / 33,513 | 22,297 / 22,442 / 22,995 | 32,360 / 30,508 / 34,891 |
| fix4 第 1 至 3 轮 | 33,500 / 31,902 / 32,387 | 23,108 / 23,060 / 22,649 | 31,170 / 28,889 / 28,241 |
| fix4 第 4 至 7 轮 | 29,848 / 33,026 / 32,569 / 33,620 | 23,859 / 21,848 / 22,796 / 23,019 | 32,706 / 29,324 / 27,615 / 31,761 |

fix4 七轮中位数 29,324/s，cb9c 32,569/s，ca70 23,019/s；fix4 / cb9c 为 0.900，fix4 / ca70 为 1.274。fix3 三轮中位数 32,360/s，为同组 cb9c 的 0.988。fix3 与 fix4 在 S4 路径上的代码相同，只有 binary 布局不同。

PMU worker 四轮交替（3s 窗口，ops/s）：cb9c 31,823 / 32,754 / 31,553 / 32,904，fix3 31,467 / 32,882 / 31,507 / 29,386，fix4 28,879 / 32,290 / 30,133 / 31,266。fix4 每请求指令 131.4k 至 132.9k，周期 88.1k 至 99.0k，stall_frontend 42.7k 至 52.7k。

jwt 与 plain 模式不设下限：fix4 七轮中位数 jwt 34,417/s、plain 76,399/s，cb9c 为 40,999/s 与 86,059/s，比值 0.84 与 0.89。

同一 binary 在相邻几分钟内相差约 10%：cb9c 的 jwt 在一轮里是 34,669/s，其余六轮 40,546 至 42,633/s。Graviton3 的 L2 缺失落到同一插槽共享的 SLC，测量受同机其他租户影响。

## S16

S16 的 cycles profile（fix3，帧指针构建，占全部样本）：

| 位置 | 占比 |
| --- | ---: |
| 服务端连接 task | 69% |
| 其中 `handle_detached`，含 `LivecellRuntime::handle` 25.4% | 30.8% |
| 其中 writer，主要是内核 TCP 发送 | 13.6% |
| 其中读泵，主要是 tungstenite 读与系统调用 | 5.2% |
| 基准驱动的客户端 | 25.7% |
| `remember_processed`：`ReplayRing::push` 2.75%，消息与响应各序列化一次计长 2.2% | 5.2% |
| `render_page` | 4.3% |
| `decode_frame_bytes` | 4.6% |
| `finalize_command_response` 的响应校验序列化 | 2.6% |
| `validate_with_limits` 的消息序列化 | 2.4% |

`ca70bcb7` 的 `__GI___memset_generic` 占 3.07%，全部来自 tungstenite `FrameCodec::read_frame` 把读缓冲 `resize` 到 128 KiB 默认值后再读 socket。task group 的 `detachable` 与 `finish_task` 合计约 1.3%，读泵的 mpsc 约 0.6%，tokio 计时器不到 0.1%。

PMU worker 三轮交替（4s 窗口）：

| binary | ops/s | 周期 / 事件 | 指令 / 事件 | stall_frontend |
| --- | --- | --- | --- | --- |
| cb9c | 18,106 / 17,827 / 18,080 | 153.7k 至 156.5k | 255k 至 257k | 49.7k 至 53.0k |
| fix3 | 18,829 / 19,956 / 19,162 | 139.9k 至 148.5k | 212k 至 214k | 64.3k 至 72.7k |
| fix4 | 19,485 / 20,556 / 18,617 | 136.2k 至 149.5k | 202k 至 203k | 62.8k 至 76.0k |

`ca70bcb7` 为 16,949 / 17,567（两轮），周期 158.2k 至 164.4k，指令 220k。

完整 `kxed-surfaces S16` 三轮交替：cb9c 18,554 / 18,450 / 18,432（中位数 18,450），ca70 17,604 / 17,276 / 19,148（17,604），fix4 19,261 / 19,284 / 19,447（19,284）。fix4 比 21,000/s 低 8%。

S16 的剩余差距与 S4 第二层同源：fix4 每事件指令比 cb9c 少 54k，前端停顿多 15k 至 20k 周期。还能去掉的序列化是 `remember_processed` 里消息与响应的两次计长（约 2.2%）与 `finalize_command_response` 的一次（约 2.6%），合计不足以补上 8%；客户端驱动的 25.7% 与 TCP 发送不可去掉。

## 其他观察

S4 进程的 cycles 样本中 SQLite 占 2.0%（`cb9cede9` 为 0.9%），含启动时的建表。测量窗口内每 100ms 有一次 `SqlTaskStore::claim_records`，S4 没有声明任何 Task 类型也照常领取，每次重新构建 sea-query 条件并 prepare SQL。它不是本次回退的来源。

## 本机验证

在分支 `s4fix` 的 worktree 上运行：

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all` | PASS |
| `cargo clippy --locked -p kxed-plugin-auth -p kxed-plugin-authz -p kxed-plugin-session -p kxed-livecell -p kxed-plugin-livecell -p kxed --all-features --all-targets -- -D warnings` | PASS |
| `cargo nextest run --locked --no-fail-fast` 同一组包，`--all-features --all-targets` | PASS，1415 个用例通过，15 个跳过 |
| `cargo xtask fuzz lock` | PASS，`fuzz/Cargo.lock` 补上 `tower` 一行 |
| `cargo xtask code-shape` | PASS |
| `cargo test --locked -p xtask` | PASS，355 个用例 |
| `cargo xtask gate --only docs-check` | PASS |

## 清理

- 测试机：perf 保留，libc 的 uprobe 已删除，运行目录与临时 binary 移入 `/data/.trash/s4fix-20261008`。
- 控制机：两个构建容器已删除；源码目录、binary 中转目录、构建日志与缓存卷里本次新建的 7 个构建目录移入 `/data/.trash/s4fix-20261008`。其他目录与容器未改动。

## 归因：S4 在 Graviton3 上的缓存缺失

本节与下一节由原性能分析文档并入，数据见上文。

AWS 上 S4 在 `e3868034` 为 `cb9cede9` 的 0.68 倍，含 [1 vCPU 容器二分](2026-10-07-perf-1vcpu-bisect.md#归因相对-cb9cede9-的-1-vcpu-单实例回退) 四个修复的 `ca70bcb7` 为 0.654 倍，容器里只有 0.88 倍。c7gd.medium 上同机交替计数给出多出的部分（每请求，S4 kxed）：

| 每请求，S4 kxed | `cb9cede9` | `ca70bcb7` |
| --- | ---: | ---: |
| 周期 | 85k | 122k |
| 指令 | 146k | 164k |
| 前端停顿周期 | 36k | 66k |
| L1i refill | 8.0k | 10.2k |
| L1i TLB refill | 233 | 512 |
| L2 refill | 410 | 780 |
| 内核周期（内核指令两边都约 32k） | 26k | 35k |

- 第一层是多出的约 17k 条指令，与容器里的 12% 对应。
- 第二层是缓存缺失：每请求经过的代码变多后超出 Graviton3 的 64 KiB L1i 与 1 MiB L2，前端停顿多约 30k 周期，内核执行同样的指令也慢约 40%。容器所在的 Apple M 系列 L1i 为 192 KiB，看不到这一层。
- fat LTO 只收回 11%，用 1.98.1 重编 `cb9cede9` 不变慢，所以布局与编译器都不是主因。

修复是 `88ed7a11`（`serve` 前 `with_state`，handler 不再每请求转换成 `Route` 并重放 layer）与 `d48d3375`（session、auth、authz 的 `from_fn` 改为手写 tower Service，session 三层收口合成一层）。S4 每请求分配从 205 次降到 119 次，指令降到 131k，c7gd.medium 本机放置的吞吐为 `cb9cede9` 的 0.90 至 0.99 倍；前端停顿仍比 `cb9cede9` 多约 5k 周期，同一 binary 相邻几分钟相差约 10%。再加上 [HTTP 公共路径记录](2026-10-08-aws-http-path.md#归因无鉴权公共路径) 的 `c32bea97` 之后，`d12a3841` 的 ssh 放置达到 32,000/s 下限。

## 归因：S16 的 AWS 剩余差距

`5ee01122` 去掉了三处：tungstenite 每次读 socket 前把 128 KiB 默认读缓冲清零（memset 占 3.07%），读缓冲改为 8 KiB；`encode_response` 在校验时与编码时各序列化一次响应，现在只序列化一次；`validate_with_limits` 为比较长度分配整份 JSON，现在只计数。S16 从 17,604/s 升到 19,284/s，仍低于 21,000/s。每事件指令比 `cb9cede9` 少 54k，前端停顿多 15k 至 20k 周期，与 S4 的第二层同源。剩余可去掉的序列化（`remember_processed` 的两次计长约 2.2%，`finalize_command_response` 的校验约 2.6%）不足以补上 8% 的差距；基准驱动的客户端占 25.7%，task group 的两次加锁约 1.3%，读泵 mpsc 约 0.6%。

`d12a3841` 的 AWS 3 轮中位数 20,603/s，比 21,000/s 下限低 1.9%。下限按 BENCH 第 3.9 节的规则取基线 26,908/s 的 80%，基线来自 2026-09-29 的 AWS 运行，测于确认帧引入之前；S16 驱动不请求确认帧，基线与当前代码的每事件写出次数相同。下限暂不调整，理由如下：

- `remember_processed` 计长与 `finalize_command_response` 校验在 AWS 上合计约 4.8%，已大于 1.9% 的差距。这两项与请求侧的重复校验、重复计长都已在 engine 里改掉（见 [cc4cbfa9 记录的归属表](2026-10-06-cc4cbfa9-local.md#归因s16-livecell-事件往返的回退)），改后的 AWS 复测 [`c0474457`](2026-10-12-aws-c0474457.md#s16) 没有测到回升（`d12a3841` 的 0.986 倍，每操作 CPU 49.2us 对 48.5us），之后 [`fac7c6e6`](2026-10-12-fac7c6e6-aws-targeted.md#s16) 为 18,981/s，三轮都低于下限。
- 两层命令期限已合并为一个截止时刻，改后只有一次本机对照，差距在噪声内；AWS 占比 UNKNOWN，不计入这 4.8%。
- 还有一段约 25k 条每操作的来源是 UNKNOWN。

剩余部分没有全部归到已接受的功能补齐，按「门禁 FAIL 要追」保留登记，复测流程与解除条件见 [已知问题](../KNOWN-ISSUES.md#livecell-s16-residual-cost)。
