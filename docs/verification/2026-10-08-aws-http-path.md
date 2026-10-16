# 2026-10-08 AWS 1 vCPU 上 HTTP 公共路径压缩

`5acc4b23` 的 AWS 复测（[记录](2026-10-08-aws-5acc.md)）中无鉴权 HTTP（S3 与 `--http-control`）仍是 `cb9cede9` 的约 0.86 倍，S4 N=1 为 29,249/s，低于 32,000/s。本记录在一台 c7gd.medium 测试机上用 PMU 计数、`perf record` 与 malloc uprobe 定位每请求公共路径的增量，给出修复提交 `c32bea97`，并与 `cb9cede9`、`5acc4b23` 同机交替对比。

## 结论

- 每请求公共路径相对 `cb9cede9` 的增量分三类：时钟读取（准入、request context、handler 期限、慢 poll 两次、直方图结束时刻，每请求 6 次 vDSO 读取，`cb9cede9` 为 1 次）；单独一层 `DefaultBodyLimit` 路由层（每请求多一个装箱的 route future、一次 extensions 插入，axum 每层 route 还要深拷贝一次下层 service）；以及准入 service 每请求克隆时一并克隆 `GrpcDrain` 的 `CancellationToken`（克隆与析构各加一次锁）、连接每次被唤醒都要 poll 的停机 watch 与 goaway token。S3 每请求 malloc 从 30.1 次升到 34.0 次，指令从约 58k 升到约 63k。
- 修复后 S3 每请求指令 58.8k 至 59.2k、malloc 28.7 次，`cb9cede9` 为 55.5k 至 58.6k 与 30.1 次；S4 每请求指令 111k 至 113k、malloc 94.8 次，`cb9cede9` 为 133k 与 157.9 次。
- 五轮同机交替（本机放置）各轮比值的中位数：修复版 S3 为 `cb9cede9` 的 0.984 倍、`5acc4b23` 的 1.100 倍；S4 kxed 为 `cb9cede9` 的 1.093 倍、`5acc4b23` 的 1.108 倍；HTTP 对照 kxed 单实例 1 与 16 连接为 `cb9cede9` 的 0.961 与 0.965 倍、`5acc4b23` 的 1.094 与 1.093 倍。
- 剩余差距主要是前端停顿：修复版 S3 每请求用户态 L1 iTLB 缺失 104 至 106 次，`cb9cede9` 为 83 至 85 次。
- 新写入磁盘的 binary 在页缓存被清掉、重新从磁盘预读之前，iTLB 缺失是预读后的数倍（下文「页缓存与 iTLB」）。本机 A/B 每轮先清页缓存。

| 项 | 结果 |
| --- | --- |
| 公共路径根因定位 | PASS，见「定位」 |
| S3 与 HTTP 对照回到 `cb9cede9` 水平 | S3 0.984 倍；HTTP 对照 0.961 与 0.965 倍，kxed/Axum 77.3% 与 78.0%（`cb9cede9` 同轮 85.6% 与 80.5%） |
| S4 N=1 本机放置五轮 | 中位数 32,479/s，`cb9cede9` 32,526/s，`5acc4b23` 31,158/s |
| S4 N=1 下限（ssh 放置） | UNKNOWN：本次只有本机放置；按修复版对 `5acc4b23` 的 1.108 倍折算 5acc 复测记录的 29,249/s 约为 32,400/s，余量约 1%。解除条件是用修复版 binary 运行 `run.sh multi ... surfaces S4` |

## 环境

| 项 | 内容 |
| --- | --- |
| 测试机 | AWS c7gd.medium，1 vCPU（Graviton3），内网 10.50.0.11，Amazon Linux 2023，内核 6.18.48，perf 6.1.186；测量期间没有其他负载 |
| 构建 | 控制机 10.50.0.10 上以镜像 `kxed-al2023-build:e386` 新建容器 `kxed-al2023-build-httpfix`，复用 `kxed-al2023-target-cb9c` 与 `kxed-al2023-cargo-cb9c` 缓存卷；源码由 `git archive` 导出（rebase 到 main 之前的同内容提交，main 上为 `c32bea97`）；rustc 1.98.1（`48a229cea`）、cargo 1.98.1，gcc 11.5.0；`cargo build --release --locked -p kxed-bench --bin kxed-surfaces --bin kxed-gates` |
| profile 构建 | 另一个构建目录，`RUSTFLAGS='-C force-frame-pointers=yes'`、`CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`，只用于调用栈与符号归属，不参与吞吐对照 |
| 放置 | 本机放置：S3、S4 的 worker 进程内 16 个客户端；HTTP 对照直接运行 `kxed-gates` 的 N=1 worker（与 `--http-control` 扫描中 N=1 一档相同） |

## Binary

| 名称 | 代码 | SHA-256 |
| --- | --- | --- |
| cb9c `kxed-surfaces` | `cb9cede9`，rustc 1.98.0，测试机已有的 `/data/kxed-bin-cb9c` | `4c5458d6a344215413479d2d893ed7c097f0ffffa2d6df6a111a08fc3fcba476` |
| cb9c `kxed-gates` | 同上 | `863b0f9123d945718a66390014dcd9f71f5190fefd14f30d9ddd9cd4a791c119` |
| 5acc `kxed-surfaces` | `5acc4b23`，`/data/kxed-bin-5acc` | `99a58225ad577f0b12512de0ae523be790fd3199380f04bfa40100c92dc911f5` |
| 5acc `kxed-gates` | 同上 | `6a75cee87b7591707600a545f1467a02bfb5b7ee0c59d2830e05ced4c134f498` |
| 修复版 `kxed-surfaces` | `c32bea97` | `f9528fcf7ea9c8cdef8e36af427b37da514be9017e4fb14cf5066ffde66090cd` |
| 修复版 `kxed-gates` | `c32bea97` | `2bc8d38bcf3b6336e9a6c0613e7702aafc20b045af93b294e2537b1c2118a437` |
| profile cb9c / 5acc / 修复版 | 帧指针构建，只用于符号归属；cb9c 取自 [S4 与 S16 profile 记录](2026-10-08-aws-s4-s16-profile.md) 的同名构建 | `d72a2c0b…`、`97cb6a07…`、`11b04802…` |

## 命令

PMU 计数直接运行一个 worker，从准入窗口开始计数（`-D 1800` 跳过启动与预热），整个进程的计数除以窗口内完成数：

```bash
job='{"surface":"S3","mode":"kxed","clients":16,"rate":null,"warmup_ms":300,"window_ms":3000,"start_ms":<当前 epoch ms + 1500>}'
KXED_SURFACE_JOB=$job KXED_BENCH_HOST=127.0.0.1 sudo -E perf stat -D 1800 -x, -e cycles,instructions,stall_frontend,l1i_tlb_refill:u ./kxed-surfaces
KXED_SURFACE_JOB=$job KXED_BENCH_HOST=127.0.0.1 sudo -E perf stat -D 1800 -x, -e probe_libc:mallocsz ./kxed-surfaces
```

`probe_libc:mallocsz` 由 `perf probe -x /lib64/libc.so.6 -a 'mallocsz=__libc_malloc size=%x0:u64'` 建立。热点用 `perf record -e cycles -c 200003`（8s 窗口）对比两个 profile binary 每千次完成的样本差；测试机 `perf_event_max_sample_rate` 为 6200，`-c 20011` 会被限流，样本比例不可信，本记录不用。

同机交替每轮先清页缓存，再按轮换顺序对每个 binary 运行：

```bash
sync; echo 1 | sudo tee /proc/sys/vm/drop_caches
KXED_BENCH_LAUNCHER=local KXED_SURFACES_N=1 KXED_SURFACES_REPS=1 KXED_SURFACES_SECS=3 ./kxed-surfaces S3 S4
KXED_HTTP_CONTROL_WORKER=<kxed|axum> KXED_HTTP_CONTROL_CONNECTIONS=<1|16> KXED_HTTP_CONTROL_START=<当前 epoch ms + 1500> KXED_BENCH_HOST=127.0.0.1 ./kxed-gates
```

S3、S4 取 `SURFACE_SUMMARY` 的 `median_ops_per_second`，HTTP 对照取 worker 输出的 `requests / elapsed_seconds`。

## 定位

### S3 每请求计数

| 计数 | cb9c | 5acc |
| --- | ---: | ---: |
| 周期 | 29.0k 至 30.2k | 33.1k 至 34.3k |
| 指令 | 55.5k 至 58.6k | 62.5k 至 63.1k |
| stall_frontend | 10.0k 至 10.4k | 11.2k 至 12.6k |
| 用户态 L1 iTLB 缺失 | 83 至 86 | 123 至 127 |
| malloc | 30.1 | 34.0 |
| 系统调用 | 3.97 | 4.10 |

profile 中 5acc 的 vDSO 时钟读取占比是 cb9c 的约 1.4 倍。按调用者统计的每请求分配（`size < 512`）里，5acc 比 cb9c 多出：`DefaultBodyLimit` 路由层的 route future 装箱与 `MapFuture` 各 1 次、`DefaultBodyLimitKind` 插入 1 次、`DeadlineSetCookie` 的 `Arc` 与 extensions 插入各 1 次；cb9c 每请求还有重放 layer 闭包的 4 次分配，5acc 已由 `88ed7a11` 去掉。

`CancellationToken` 的克隆、析构与 `is_cancelled` 都要加 tree node 的锁。5acc 的准入 service 每请求由 axum 克隆一次，其中的 `GrpcDrain` 克隆与析构各加一次锁；连接 task 每次被唤醒都要 poll 停机 watch、goaway token 与连接取消 token 三个 future。

### 页缓存与 iTLB

刚经 tar 或 scp 写入磁盘的 binary，iTLB 缺失远高于从磁盘预读进页缓存的 binary：修复过程中的一个中间 binary 写入后每请求用户态 iTLB 缺失为 390 次，清掉页缓存后同一文件为 105 次，3s 窗口完成数随之从 239k 至 240k 升到 243k 至 246k。两种状态下 text 都没有 2 MiB 映射（`FilePmdMapped` 为 0），覆盖 90% 用户态样本的 4 KiB 代码页数是 cb9c 114 页、5acc 129 页、该中间 binary 123 页，代码页数不能解释这个差距。原因推测是内核对预读产生的大 folio 使用连续 PTE 映射，UNKNOWN。`run.sh push-bin` 每次都重新写入 binary，ssh 放置的各 revision 处在同一状态；本机交替对比旧 binary 与新 binary 时，不清页缓存会低估新 binary。

## 修复

提交 `c32bea97` 只改 `kxed-core` 的 request 与慢 poll 模块和 facade 的 HTTP 协议层，行为、状态码、指标与合同不变：

| 项 | 改动 |
| --- | --- |
| 时钟 | 准入只读一次时钟，request context 的起点、耗时直方图与 handler 期限共用；poll 结束时刻同时用于慢 poll 判定（`kxed_core::observe_poll`）、直方图与期限检查。每请求从 6 次降到 3 次（准入、慢 poll 起点、poll 结束） |
| body 上限 | `DefaultBodyLimit` 不再单独包一层 route，由准入层对带 body 的请求写入，SecurityPlugin 与路由在内层照常覆盖；空请求体用不到这个上限 |
| 准入 service | 共享状态放进一个 `Arc`，axum 每请求克隆 route service 时只增一次引用计数 |
| 取消 token | `RequestContext` 的取消 token 第一次 `cancellation()` 才分配，之前的 `cancel()` 只记下结果 |
| 连接信号 | listener 用一个收口 token 汇合停机与 goaway（goaway 为父 token，accept 循环退出或被 abort 时取消）；连接的取消与收口 token 挂在自己的 waker 上，只在它们被唤醒时重新 poll |
| 其他 | span 被过滤时不解析 `traceparent`；WebSocket 连接槽先按余量判断再查 upgrade 头；耗时直方图已登记的序列在读锁内计数，不克隆 `Arc`；拒绝、超时、panic、5xx 日志等冷路径移出热函数并标 `#[cold]` |

## 修复前后

### PMU（每轮先清页缓存，两轮）

| 计数 | cb9c | 5acc | 修复版 |
| --- | ---: | ---: | ---: |
| S3 周期 | 29.0k / 30.2k | 33.3k / 34.3k | 30.3k / 30.7k |
| S3 指令 | 55.5k / 58.6k | 62.5k / 62.8k | 58.8k / 59.2k |
| S3 stall_frontend | 10.0k / 10.4k | 11.8k / 12.6k | 10.1k / 10.3k |
| S3 用户态 iTLB 缺失 | 83 / 85 | 123 / 127 | 104 / 106 |
| S3 malloc | 30.1 | 34.0 | 28.7 |
| S4 周期 | 82.1k / 86.9k | 83.6k / 83.7k | 81.4k / 83.2k |
| S4 指令 | 133.2k / 133.1k | 118.0k / 119.3k | 112.7k / 111.4k |
| S4 stall_frontend | 37.4k / 42.0k | 43.0k / 42.1k | 42.3k / 44.6k |
| S4 用户态 iTLB 缺失 | 183 / 183 | 225 / 228 | 205 / 206 |
| S4 malloc | 157.9 | 104.8 | 94.8 |

S4 修复版指令比 cb9c 少 16%，周期相当，前端停顿多约 3k 周期。

### 同机交替五轮

单位 /s，各 binary 每轮一次，中位数与各轮值：

| 项 | cb9c | 5acc | 修复版 |
| --- | ---: | ---: | ---: |
| S3 kxed | 85,309 | 75,783 | 83,355 |
| S3 axum | 106,963 | 106,573 | 86,772 |
| S4 kxed | 32,526 | 31,158 | 32,479 |
| S4 jwt | 39,736 | 32,562 | 36,508 |
| S4 plain | 82,650 | 75,376 | 83,477 |
| HTTP kxed，1 连接 | 79,442 | 69,466 | 76,026 |
| HTTP kxed，16 连接 | 92,795 | 82,160 | 89,716 |
| HTTP axum，1 连接 | 92,788 | 96,774 | 98,363 |
| HTTP axum，16 连接 | 115,262 | 115,444 | 115,077 |

第 1、2 轮整机变慢（三个 binary 的 HTTP 1 连接都只有其他轮的一半左右，S3 axum 也低约 20%），各轮比值仍一致，所以按同轮比值取中位数：

| 项 | 修复版 / cb9c | 各轮 | 修复版 / 5acc | 各轮 |
| --- | ---: | --- | ---: | --- |
| S3 kxed | 0.984 | 1.099 / 0.977 / 0.970 / 1.002 / 0.984 | 1.100 | 1.056 / 1.131 / 1.100 / 1.123 / 1.082 |
| S4 kxed | 1.093 | 1.095 / 1.093 / 1.011 / 1.145 / 0.916 | 1.108 | 1.108 / 1.239 / 1.042 / 1.145 / 0.979 |
| S4 jwt | 0.895 | 0.872 / 1.001 / 0.955 / 0.895 / 0.788 | 1.118 | 1.094 / 1.172 / 1.122 / 1.118 / 1.084 |
| S4 plain | 1.006 | 0.947 / 1.006 / 0.997 / 1.010 / 1.010 | 1.115 | 1.066 / 1.115 / 1.132 / 1.130 / 1.078 |
| HTTP kxed，1 连接 | 0.961 | 0.954 / 0.969 / 0.961 / 0.970 / 0.947 | 1.094 | 1.107 / 1.105 / 1.084 / 1.088 / 1.094 |
| HTTP kxed，16 连接 | 0.965 | 0.965 / 0.949 / 0.961 / 0.968 / 0.966 | 1.093 | 1.103 / 1.083 / 1.077 / 1.093 / 1.094 |

5acc / cb9c 同口径为 S3 0.892、S4 kxed 0.971、S4 jwt 0.800、S4 plain 0.894、HTTP 0.877 与 0.883。

## 本机验证

在分支 `httpfix` 的 worktree 上运行：

| 命令 | 结果 |
| --- | --- |
| `cargo fmt --all` | PASS |
| `cargo clippy --locked -p kxed-core -p kxed --all-features --all-targets -- -D warnings` | PASS |
| `cargo nextest run --locked --no-fail-fast -p kxed-core -p kxed -p kxed-plugin-session --all-features --all-targets` | PASS，931 个用例通过，8 个跳过；4 个标为 LEAK（`app::config_check_tests` 两个、`shutdown_budget_matrix` 两个），未与基线比对 |
| `cargo nextest run --locked --no-fail-fast -p kxed-plugin-auth -p kxed-plugin-authz -p kxed-plugin-security --all-features --all-targets` | PASS，215 个用例通过，9 个跳过 |
| `cargo xtask code-shape` | PASS |
| `cargo test --locked -p xtask` | PASS，355 个用例 |
| `cargo xtask gate --only docs-check` | PASS |

## 未覆盖项

- S4 N=1 的 ssh 放置下限为 UNKNOWN，折算余量约 1%。
- S4 jwt 仍为 `cb9cede9` 的 0.895 倍，HTTP 对照为 0.96 倍，剩余差距对应前端停顿与 iTLB 缺失，本次没有处理。
- S16 不在本次范围。
- 页缓存状态影响 iTLB 的机制为 UNKNOWN。

## 清理

- 测试机：libc 的 uprobe 已删除，运行目录与临时 binary 移入 `/data/.trash/httpfix-20261008`；`/data/kxed-bin-cb9c` 与 `/data/kxed-bin-5acc` 未改动。
- 控制机：构建容器 `kxed-al2023-build-httpfix` 已删除；源码包、binary 中转目录与缓存卷里本次新建的 `httpfix-prof` 构建目录移入 `/data/.trash/httpfix-20261008`。缓存卷的 `release` 目录照常复用，其中的产物现在是 `c32bea97` 的；其他目录、容器与缓存卷未改动。

## 归因：无鉴权公共路径

本节由原性能分析文档并入，数据见上文。

无鉴权公共路径的增量有三处：每请求读 6 次 vDSO 时钟（`cb9cede9` 为 1 次）；`DefaultBodyLimit` 单独一层 route，每请求多 3 次分配并让 axum 多深拷贝一次下层 service；准入 service 每请求被克隆时 `CancellationToken` 的克隆与析构各加一次锁，连接每次唤醒还要 poll 停机与 goaway 两个 future。`c32bea97` 让准入只读一次时钟并复用到慢 poll、直方图与期限，body 上限并入准入层，取消 token 按需分配，连接信号只在自身被唤醒时 poll，冷路径标 `#[cold]`。修复后 S3 每请求 malloc 从 34.0 次降到 28.7 次（`cb9cede9` 30.1），S4 指令 111k 至 113k、malloc 94.8 次（`cb9cede9` 133k、157.9）；c7gd.medium 本机放置五轮交替中，S3 为 `cb9cede9` 的 0.984 倍，HTTP 对照 0.961 与 0.965 倍，S4 kxed 为 1.093 倍。剩余差距在前端停顿与 iTLB 缺失（S3 用户态 104 对 84 次/请求）。测量时刚写入磁盘的 binary 未经页缓存预读，iTLB 缺失是预读后的 3 到 4 倍，A/B 前要先清页缓存，做法见 [benchmark README 的实例放置](../../benchmark/README.md#实例放置)。ssh 放置的复测结果见 [2026-10-08 `d12a3841` AWS 记录](2026-10-08-aws-d12a.md)；单实例 HTTP 与轻量 dispatch 相对 `cb9cede9` 剩余的差距登记在 [已知问题](../KNOWN-ISSUES.md) 的 `http-1vcpu-fixed-cost` 与 `dispatch-1vcpu-regression`。

`d12a3841` 之后公共路径又加了每请求与每响应的工作，主体在 `f44105c8`（提交说明见 `3f9ce0ca`），`c558e69b` 与 `7bda5753` 有后续修改：每个非 operations 请求查一次来源 extension、构造长响应并发闸门，有请求体时接上进程级请求体字节计量（`7bda5753` 起为原子计数）；每个非 gRPC 响应读 Content-Type 比较前缀，`AdmittedResponse` 多一个字段，future 随之变大；连接 IO 外加写期限包装。这些是功能补齐，按上文的机制在 Graviton3 上可能再增加前端停顿，AWS 上的实测见 [`fac7c6e6` 记录](2026-10-12-fac7c6e6-aws-targeted.md#证据边界s4-下限的候选)。
