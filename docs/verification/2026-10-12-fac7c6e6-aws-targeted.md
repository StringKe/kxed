# 2026-10-12 AWS 定向复测（fac7c6e6）

`fac7c6e6` 在 AWS 参考环境上以 ssh 放置复测了 S4、S9、S13、S15、S16 五个性能面与 `dispatch --local-breakdown`。`c0474457..fac7c6e6` 改动被测路径的提交有两个：`af3c9fb0` 让 Task、Event 与 Resident 的 CBOR 解码复用线程内 scratch，Resident 编码只分配一次；`fac7c6e6` 把 S9 驱动的校验从每次 CBOR 解码改为按框架编码的前缀比较字节。对照对象是 [`c0474457`](2026-10-12-aws-c0474457.md)、[`d12a3841`](2026-10-08-aws-d12a.md) 与 [`cb9cede9`](2026-10-02-aws-cb9c.md)。

结论：

- PASS：S13 N=1 为 297,586/s，高于 290,000/s 下限 2.6%，三轮 296,327 至 297,789 都高于下限；是 `c0474457` 的 1.042 倍、`d12a3841` 的 0.935 倍。
- FAIL：S4 N=1 为 28,455/s，低于 32,000/s 下限 11.1%，三轮都低于下限；是 `c0474457` 的 1.012 倍，没有回升。
- FAIL：S9 N=1 为 43,406/s，低于 49,000/s 下限 11.4%，三轮都低于下限；是 `c0474457` 的 1.046 倍，其中含驱动口径的变化，见 [S9](#s9)。
- FAIL：S16 N=1 为 18,981/s，低于 21,000/s 下限 9.6%，三轮都低于下限；是 `c0474457` 的 0.934 倍。两个提交都不在 S16 的被测路径上，归属 UNKNOWN，见 [S16](#s16)。
- PASS：S15 没有 N=1 下限，基线、过载与恢复判据满足；N=1 为 791,630/s，是 `c0474457` 的 1.063 倍、`d12a3841` 的 0.640 倍。
- PASS：五个面的 N=10 倍率 9.86 至 10.93，都不低于 9.0；`dispatch --local-breakdown` 输出 `DISPATCH PASS`。
- UNKNOWN：S16 每操作 CPU 按 BENCH 只在 macOS arm64 判定。
- 载荷编解码往返每次调用 2.748us，`c0474457` 为 2.819us，低 2.5%；完整 `#[dispatch]` 为同轮 Tokio 的 0.432 倍（`c0474457` 0.410）。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `fac7c6e6`（`fac7c6e6963358a2816693da996f1f776374d8ba`，工作区干净），源码由 `git archive HEAD` 导出；`c0474457..fac7c6e6` 没有改动 `benchmark/aws`，控制机运行目录的脚本取自同一份源码 |
| 构建 | 控制机上以镜像 `kxed-al2023-build:e386` 新建容器 `kxed-al2023-build-fac7`，复用 `kxed-al2023-target-cb9c` 与 `kxed-al2023-cargo-cb9c` 两个缓存卷；rustc 1.98.1（`48a229cea`）、cargo 1.98.1（`797e8a9bc`），gcc 11.5.0；`cargo build --release --locked -p kxed-bench --bins`，3m59s |
| 机器 | 与 `c0474457` 记录相同：ap-south-1a，控制机 c7gd.2xlarge（10.50.0.10），测试机 10 台 c7gd.medium（Graviton3 1 vCPU，10.50.0.11 至 10.50.0.20） |
| 放置 | `KXED_BENCH_LAUNCHER=ssh`，控制机 binary 目录 `/data/kxed-ctl-fac7`，各机实例目录 `/data/kxed-bin-fac7`，NFS 共享目录 `/data/kxed-shared-fac7`，控制机专用密钥 `~/.ssh/kxed-bench-ctl-fac7`；每次运行前由 `run.sh pids` 设置不重叠的 PID 起点 |
| 页缓存 | `push-bin` 结束时自带一次清页缓存（BENCH 第 3.8 节），测试机清后 `Cached` 为 29 至 37 MB，控制机 72 MB；之后不再清 |
| 时间 | 2026-10-12 13:47:58 至 14:03:24 UTC 串行执行。测量前 10 台测试机 1 分钟负载 0.00 至 0.05，没有 kxed 进程与 NFS 挂载；测量期间没有构建与其他负载 |

`run.sh push-bin` 在控制机与 10 台测试机上逐台核对 12 个文件的 SHA-256，11 台全部一致。

| release binary | SHA-256 |
| --- | --- |
| `kxed-bench-compare` | `f0a0e5bb89bc4e9c4e757f64b4420da818e3dc005823c932cdc55b87fbcc44c0` |
| `kxed-browser` | `ab1e31668a36546fa4375f125b27e5768472500a20eb6fad1827800265a1640f` |
| `kxed-dispatch-orchestrator` | `dc8512066425f7aed89ad701ab09f59e2d1b474b64f03ee104d68403bf8765a2` |
| `kxed-event-orchestrator` | `593a6b26adeb810163e56e00843934d4e6e9348972b837f5d80d8175d52eb911` |
| `kxed-gates` | `392614140bbf76c1c1d4c507f090c8fa77d31f35b025e468fb4accd7fd4e91df` |
| `kxed-node` | `cdee626422cd093199b7ce1d0b89d8ae827ad86d367d4160309c130f5b4c8bba` |
| `kxed-orchestrator` | `abf84d9df60db8f97f6ea88b76fb4f8db09fd9e0ab1b31d3d7663a91bb6d6705` |
| `kxed-resident-node` | `f21b4280e7f099f65207060a496d891f66e08124ea9f0a4be9d9e6107667f4ab` |
| `kxed-resident-orchestrator` | `c9a640926450805066dd9d573fbb6800cb7ee58a4be96fcd345aa7b0ec52d6d8` |
| `kxed-saturate` | `be08e7d6d753d2b7c629fbd62eccf7421e6b9cb2cb7c31fd6e1facd344aa4d38` |
| `kxed-surfaces` | `d2d9c62aa3ed157bcef09000bcec35bd19e5ef1d65cdf300863210003815cddb` |
| `kxed-task-orchestrator` | `2458f5cdee851c2dc6f9a225daa18089eaa1932a2fff79d674d5b96797c64b5a` |

本轮没有启动数据库与外部服务，单实例 B/F、HTTP 对照、轻量 dispatch 与其余性能面不在范围内，它们的最近证据仍是 `c0474457`。`report.sh ena` 对两次运行的 ENA 计数输出 `all zero`。

## 结果总表

| 项 | 关键结果 | 判定 / 退出码 |
| --- | --- | --- |
| 性能面 S13 | N=1 297,586/s，下限 290,000/s；倍率 9.98 | PASS |
| 性能面 S4 | N=1 28,455/s，下限 32,000/s；倍率 9.88 | FAIL |
| 性能面 S9 | N=1 43,406/s，下限 49,000/s；倍率 9.86 | FAIL |
| 性能面 S16 | N=1 18,981/s，下限 21,000/s；倍率 10.93 | FAIL |
| 性能面 S15 | N=1 791,630/s；倍率 9.95，基线、过载与恢复无错误 | PASS |
| `dispatch --local-breakdown`，10.50.0.11 | 完整 dispatch 为 Tokio 的 0.432 倍，载荷编解码 2.748us | PASS / 0 |

`run.sh multi surf-fac7 surfaces S4 S9 S13 S15 S16` 在 13:48 至 14:03 运行（15 分钟），退出码 1，输出 `SURFACE_FAIL` 三行（S4、S9、S16）与 `SURFACES THRESHOLDS UNKNOWN`。`SURFACES THRESHOLDS UNKNOWN` 来自 S16 `cpu_us_per_op` 预算只在 macOS arm64 判定，退出码 1 对应三个下限 FAIL。

## 性能面

窗口为默认的每档每模式 3 次、预热 300ms、测量 3s，N 为 1 与 10。吞吐为 3 次中位数，倍率为 N=10 与 N=1 之比，下限与基线见 [BENCH 第 3.9 节](../BENCH.md#39-性能面)。本轮没有复跑。

| ID | N=1 kxed | N=1 三次 | N=1 下限 | 本次 / 基线 | 本次 / `c0474457` | 本次 / `d12a3841` | 本次 / `cb9cede9` | N=10 kxed | 倍率 | 倍率下限 | 判定 |
| --- | ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | --- |
| S4 | 28,455/s | 26,135 / 28,455 / 29,242 | 32,000/s | 0.702 | 1.012 | 0.878 | 0.828 | 281,010/s | 9.88 | 9.0 | FAIL |
| S9 | 43,406/s | 43,345 / 43,406 / 45,647 | 49,000/s | 0.708 | 1.046 | 0.877 | 0.753 | 428,129/s | 9.86 | 9.0 | FAIL |
| S13 | 297,586/s | 297,789 / 296,327 / 297,586 | 290,000/s | 0.821 | 1.042 | 0.935 | 0.943 | 2,969,496/s | 9.98 | 9.0 | PASS |
| S15 | 791,630/s | 777,233 / 791,630 / 801,915 | | | 1.063 | 0.640 | 0.527 | 7,878,782/s | 9.95 | | PASS |
| S16 | 18,981/s | 18,864 / 18,981 / 20,103 | 21,000/s | 0.705 | 0.934 | 0.921 | 1.029 | 207,502/s | 10.93 | 9.0 | FAIL |

对照比（对照模式相对 kxed 的吞吐比，N=1，N=10）：S4 为 jwt 1.08、1.19，plain 2.87、2.97；S15 为 tokio 1.57、1.59（`c0474457` 为 1.67、1.72）。

五个面的基线阶段没有错误与有界拒绝，对照模式也没有。2 倍过载 goodput 三轮中位数为容量的 91% 至 104%，恢复吞吐三轮中位数为容量的 90% 至 102%，单轮最低是 S4 第 3 轮的 86% 与 87%；过载与恢复阶段没有错误与拒绝，过载前后 RSS 增量不超过 0.90 MiB（S16）。S16 每事件回执 325 字节（上限 359 B，PASS）；`cpu_us_per_op` 中位数 52.7us（`c0474457` 为 49.2us，上限为 72.6us），非 macOS arm64 记 UNKNOWN。

kxed 模式的分位延迟（us，中位数所在轮次）：

| ID | N=1 p50/p99/p999 | `c0474457` N=1 |
| --- | --- | --- |
| S4 | 596/799/1,507 | 596/799/1,507 |
| S9 | 384/515/1,302 | 403/541/1,302 |
| S13 | 35/113/247 | 40/113/260 |
| S16 | 925/1,181/1,832 | 839/1,125/1,745 |

### S13

S13（Resident 调用）N=1 为 297,586/s，三轮相差 0.5%，高于下限 2.6%，是 `c0474457` 285,547/s 的 1.042 倍。被测路径上的变化是 `af3c9fb0` 的 Resident 编码只分配一次与解码复用 scratch；`c0474457` 两次运行的 6 轮在 285,140 至 287,786 之间，本次三轮都高于这个区间。相对 `d12a3841` 318,214/s 仍为 0.935 倍。

### S4

S4 N=1 为 28,455/s，是 `c0474457` 的 1.012 倍，落在 `c0474457` 两次运行 6 轮（27,079 至 28,162）的离散附近，没有回升；两个提交都不在 S4 的被测路径上。同轮 `jwt` 为 30,682/s（`c0474457` 32,393/s），`plain` 为 81,733/s（`c0474457` 78,778/s）。下降集中在鉴权链的判断不变，见 [`c0474457` 记录](2026-10-12-aws-c0474457.md#s4)。2 倍过载三轮 goodput 为容量的 91%、95%、86%，满足判据。

### S9

S9（Presence push 与 route）N=1 为 43,406/s，三轮 43,345 / 43,406 / 45,647，离散 5%（`c0474457` 为 17%），三轮都低于下限；p50 从 403us 降到 384us。

驱动口径与前几次不同：`c0474457` 的驱动自 `57564e37` 起每次操作多一次 CBOR 解码，客户端与服务端同进程，这次解码计入吞吐；`fac7c6e6` 改为按框架编码的前缀比较字节，`d12a3841` 与 `cb9cede9` 的驱动也没有这次 CBOR 解码。本次 / `c0474457` 的 1.046 倍包含驱动去掉解码的部分，服务端与 `d12a3841` 在驱动口径上更接近，本次是 `d12a3841` 的 0.877 倍。`af3c9fb0` 改的是 Event 解码，S9 服务端 handler 按字节解析 push 帧，事件只经 `ctx.push` 编码，不经过载荷解码。下降来源仍是服务端 Event 编码改为 CBOR 的 `977d90d9` 等候选，归属 UNKNOWN。

### S16

S16 N=1 为 18,981/s，三轮 18,864 / 18,981 / 20,103 都低于下限，是 `c0474457` 的 0.934 倍；p50 从 839us 升到 925us，`cpu_us_per_op` 从 49.2us 升到 52.7us。`af3c9fb0` 只改 Task、Event 与 Resident 的载荷编解码，`fac7c6e6` 只改 S9 驱动，都不在 Livecell 事件往返的路径上。本次三轮低于 `c0474457` 两次运行 6 轮的下沿 19,376，S16 在同一份被测代码上的离散区间向下扩大，归属 UNKNOWN。本轮没有复跑。

### S15

S15（dispatch 调用）N=1 为 791,630/s，是 `c0474457` 的 1.063 倍、`d12a3841` 的 0.640 倍，Tokio 对照比从 1.67 降到 1.57。S15 没有下限，按判据 PASS。dispatch 与 Event 共用载荷编码，`af3c9fb0` 的解码复用 scratch 在被测路径上，见 [dispatch](#dispatch) 的拆分。

## dispatch

`run.sh multi dispatch-lb-fac7 dispatch --local-breakdown`（10.50.0.11，1 个 1 线程 App，5 轮中位数）：

| 方式 | 次/s | 每次调用 App CPU，us | `c0474457`，us | `d12a3841`，us |
| --- | ---: | ---: | ---: | ---: |
| Tokio 直接执行 | 402,999 | 2.167 | 2.101 | 2.115 |
| Tokio 加载荷编解码往返 | 191,927 | 4.915 | 4.920 | 2.048 |
| 完整 `#[dispatch]` | 174,128 | 5.417 | 5.577 | 4.235 |
| `u64` 参数的 `#[dispatch]` | 400,318 | 2.181 | 2.457 | 2.338 |

差值归因：载荷编解码往返 2.748us（`c0474457` 2.819us），除编解码外的 dispatch 路径 0.502us（0.656us），结构体参数 3.237us（3.120us）。完整 dispatch 为 Tokio 的 0.432 倍（`c0474457` 0.410，`d12a3841` 0.534），`u64` 参数的为 0.993 倍（`c0474457` 0.874，`d12a3841` 0.917）。编解码往返每次调用的 App CPU 与 `c0474457` 相同（4.915 对 4.920us），`af3c9fb0` 在 1 vCPU 上没有明显降低 CBOR 编解码成本；`u64` 参数一项的变化不经过载荷编解码，本轮只跑了一次，归属 UNKNOWN。

## 与 `c0474457`、`d12a3841` 及 `cb9cede9` 的对比

| 项目 | `cb9cede9` | `d12a3841` | `c0474457` | `fac7c6e6` | 本次 / `c0474457` | 本次 / `d12a3841` |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| S4 N=1（下限 32,000/s） | 34,382/s | 32,424/s | 28,120/s | 28,455/s | 1.012 | 0.878 |
| S9 N=1（下限 49,000/s） | 57,662/s | 49,474/s | 41,489/s | 43,406/s | 1.046 | 0.877 |
| S13 N=1（下限 290,000/s） | 315,416/s | 318,214/s | 285,547/s | 297,586/s | 1.042 | 0.935 |
| S16 N=1（下限 21,000/s） | 18,448/s | 20,603/s | 20,313/s | 18,981/s | 0.934 | 0.921 |
| S15 N=1 | 1,502,510/s | 1,236,129/s | 744,903/s | 791,630/s | 1.063 | 0.640 |
| `--local-breakdown` dispatch / Tokio | | 0.534 | 0.410 | 0.432 | | |
| 载荷编解码往返，us | | -0.067（postcard） | 2.819 | 2.748 | 0.975 | |

S13 回到下限之上；S4 与 S9 仍低于下限约 11%；S16 比 `c0474457` 低 6.6%，仍低于下限。

## 命令

```bash
# 本机
git archive --format=tar.gz -o src-fac7.tar.gz HEAD
# 控制机，/data/kxed-run-fac7；env-fac7.sh 把 KXED_AWS_* 与 KXED_BENCH_* 目录变量指向带 fac7 后缀的新目录，并设 KXED_BENCH_LAUNCHER=ssh
ssh-keygen -t ed25519 -N '' -f ~/.ssh/kxed-bench-ctl-fac7   # 公钥经本机加入 10 台测试机的 authorized_keys
docker run -d --name kxed-al2023-build-fac7 --platform linux/arm64 -v /data/kxed-src-fac7:/work -v kxed-al2023-target-cb9c:/target -v kxed-al2023-cargo-cb9c:/root/.cargo/registry kxed-al2023-build:e386 sleep infinity
docker exec kxed-al2023-build-fac7 bash -lc 'cd /work && CARGO_TARGET_DIR=/target cargo build --release --locked -p kxed-bench --bins'
./run.sh setup
./run.sh push-bin   # 结束时清页缓存
./run.sh multi surf-fac7 surfaces S4 S9 S13 S15 S16
./run.sh multi dispatch-lb-fac7 dispatch --local-breakdown
./run.sh teardown
```

控制机运行目录的脚本取自 `fac7c6e6` 的 `benchmark/aws`，本次没有修改。日志复制在本机 `~/kxed-verification/aws-fac7/`，不入库。

## 清理

- `run.sh teardown`（14:04:45）卸载了 10 台测试机的 NFS，撤销了专用公钥，停止 `nfs-server`，还原了控制机的 `authorized_keys`（1 行）与 `~/.ssh/config`（运行前不存在，运行后同样不存在），把日志、运行临时目录、共享目录、状态目录、导出文件与专用密钥移入 `/data/.trash/run-20261012-140445`。之后逐台核对 10 台测试机：`authorized_keys` 回到运行前的 1 行，其中没有 `kxed-bench-ctl-fac7`，没有 `kxed-shared` 挂载与 kxed 进程；用该密钥登录 10.50.0.11 与 10.50.0.20 都是 `Permission denied`。控制机没有 kxed 进程，`nfs-server` 为 `inactive`。
- 本轮没有启动数据库与外部服务容器，没有口令文件。`run-20261012-140445` 内检索 `SURFACE` 命中 1 个文件，日志已在移动前复制到本机。
- 保留控制机 `/data/kxed-ctl-fac7`、`/data/kxed-src-fac7`、`/data/kxed-run-fac7`，以及控制机与 10 台测试机上的 `/data/kxed-bin-fac7`；构建容器 `kxed-al2023-build-fac7` 已停止，容器、镜像 `kxed-al2023-build:e386` 与两个缓存卷保留。

## 证据边界：复测范围

本节与下面各节由原 BENCH 第 1.1 节并入，写的是本记录完成时各门槛项的状态与候选，之后的状态以已知问题的对应行为准。

- 本记录复测 S4、S9、S13、S15、S16 与 `dispatch --local-breakdown`：S13 回到 N=1 下限之上，S4、S9、S16 未达到，五个面的 N=10 倍率全部达到。
- [`c0474457`](2026-10-12-aws-c0474457.md) 复测单实例 B/F、HTTP 对照、dispatch 与不需要外部数据库的 16 个性能面（S1-S11、S13、S15-S17、S19），S5-S8、S17、S19 的 N=1 下限与其余面的 N=10 倍率以它为准；再上一次 [`d12a3841`](2026-10-08-aws-d12a.md) 只有 S16 未达到。
- 完整多机批次截至 [`e3868034`](2026-10-07-aws-e386.md)，它包含 Fabric 加密、S16 修复与 MySQL group commit；需要外部数据库的面（S12、S12b、S18、S23）、S24 与 BENCH 第 3.5 至 3.7 节仍以它为准。S24 的数据在进程内，没有 AWS N=1 下限，AWS 上只判回执字节，所以不在 `d12a3841` 与 `c0474457` 的复测范围内。
- 这些倍率与 N=1 实测只代表所标 revision，不能当作当前 HEAD 的容量用于规划；本机回环测不出扩容倍率。

## 证据边界：S4 下限的候选

- 参考环境 ssh 放置 3 次 N=1 中位数在本记录为 28,455/s（三轮 26,135、28,455、29,242），低于 32,000/s 下限 11.1%。上一次 `c0474457` 的 28,120/s 在同一轮稍后复跑仍低于下限，排除了单次波动；同轮无鉴权的 S3 与 `--http-control` kxed 单实例与 `d12a3841` 相差不超过 3.3%，走授权层的 S4 `jwt` 为 0.845 倍，下降集中在鉴权链，见 [记录](2026-10-12-aws-c0474457.md#s4)。最近一次达到下限的是 `d12a3841` 的 32,424/s，见 [记录](2026-10-08-aws-d12a.md#s4)；同一 binary 相邻几分钟可相差约 10%。这些运行都以「分发后清一次页缓存」为测量前提。
- S4-plain 本机归属 UNKNOWN：在校准画像主机上与锚点 `ce0ccf10` 交替过两次，都不足以归属。[第 36 轮记录](2026-10-11-19f8319d-r36-perf-s4-plain-anchor.md)在未提交工作区上各跑 3 次 `kxed-surfaces S3 S4`，S4-plain 中位数 1.1471 比锚点 1.1313 高 1.4%，升幅来自 `plain` 一侧更快，但不满足工作区干净的前提；干净的 `6be24bc7` 上各跑 3 次，S4-plain 中位数高 4.9%，同一 revision 3 次之间的离散（7.1% 与 15.2%）大于这个差，同一 revision 的 perf-smoke PASS，S4-plain 为 1.1410，上限 1.588，见 [记录](2026-10-11-6be24bc7-perf-s4-plain-and-smoke.md)。更早工作区干净的 `87ebe624` 上 3 次 perf-smoke 的比值中位数 S3 1.0540、S25 1.0832、S4-plain 1.1454，都在上限内，见 [校准记录](2026-10-09-87ebe624-perf-smoke-calibration.md#比值)。本机测不到 Graviton3 的前端停顿。

候选：

- `d12a3841` 之后给每个请求和响应加了工作的 `f44105c8`（提交说明见 `3f9ce0ca`）、`c558e69b` 与 `7bda5753`：长响应并发闸门、请求体字节计量、Content-Type 前缀比较与写期限，见 [HTTP 公共路径记录](2026-10-08-aws-http-path.md#归因无鉴权公共路径)。
- 改了鉴权链的 `7caeea58`（`GuardAccess` 改为 async fn 并装箱）、`d0154515`（`require_identity` 改为 async）、`1310bad4`（`AuthStore` 经 `SharedAuthStore` 装箱）、`43ca3c63`（`SessionBackend` 装箱）与 `8a4f4b66`（token 身份的 `grants` 只读一次认证记录）。
- 第 49 轮给每个公网 HTTP 请求加的两层，都落在 S3、S4 的公共 HTTP 路径上：`c62bb314` 的 `CookieLayer`（`crates/kxed/src/protocol/http/admission.rs` 对全部请求挂载，每个请求分配一个 `Arc<Mutex<CookieJar>>` 并解析全部 Cookie 头，handler 不用 `Cookies` 时也执行）；`071d8120` 的维护 stage（`crates/kxed/src/protocol/http/maintenance/mod.rs`，有 `TaskService` 就以 `from_fn_with_state` 安装，每个请求 clone 一次状态接收端并 await 一次）。
- `467eea2d` 的 `ClientIp` 层：安装 `SecurityPlugin` 时 `plugins/security/src/layer.rs` 对全部请求挂一层 `from_fn`，每个请求 clone 一次 `Arc` 并装箱一次 future；`trusted_proxy.policy = "forwarded_headers"` 时它解析一次可信转发头（合计至多 2048 bytes），对至多 64 个 CIDR 线性匹配，限流 key（`plugins/security/src/rate.rs`）读这层写入的扩展，不再解析第二遍。`benchmark/src/launch/mod.rs` 的裸 kxed 对照组不注册 `SecurityPlugin`，S3、S4 与 perf-smoke 因此测不到这一层的成本，记 UNKNOWN。

## 证据边界：S9 下限的候选

参考环境 ssh 放置 3 次 N=1 中位数在本记录为 43,406/s（三轮 43,345、43,406、45,647），低于 49,000/s 下限 11.4%，是 `d12a3841` 49,474/s 的 0.877 倍。本记录把驱动的每次 CBOR 解码（`57564e37` 起计入吞吐）改为按前缀比较字节，与 `d12a3841` 的驱动口径一致。`c0474457` 上同轮单实例 B0 与 S1 为 `d12a3841` 的 0.999 与 1.003 倍，主机没有变慢，见 [记录](2026-10-12-aws-c0474457.md#s9)。S9 走业务 TCP，不经过身份复查，服务端 handler 不做载荷解码，被测路径上的候选是服务端 Event 编码改为 CBOR 的 `977d90d9`；没有同机 A/B，归属 UNKNOWN。

## 证据边界：S16 下限

参考环境 ssh 放置 3 次 N=1 中位数在本记录为 18,981/s，三轮都低于 21,000/s 下限，低 9.6%。上一次 `c0474457` 为 20,313/s，同轮复跑 21,264/s，见 [记录](2026-10-12-aws-c0474457.md#复跑)；`d12a3841` 为 20,603/s，与修复前 `cb9cede9` 的 18,448/s 接近，更早的数字见 [`5acc4b23` 记录](2026-10-08-aws-5acc.md#s16)。c7gd.medium 本机放置与 ssh 放置一致，见 [profile 记录](2026-10-08-aws-s4-s16-profile.md#s16)。本记录相对 `c0474457` 的两个新提交不在 S16 路径上，剩余部分是每事件代码量带来的前端停顿，还有一段归属 UNKNOWN，没有全部归到已接受的功能补齐，见 [profile 记录的归因](2026-10-08-aws-s4-s16-profile.md#归因s16-的-aws-剩余差距)。

## 证据边界：之后未测的改动

本记录之后落在每请求路径上、没有 AWS 复测的提交：

- session 摘要：`0b7150fe` 让 session store 与认证记录只存 session id 的摘要，`SessionKey::of`（`plugins/session/src/key.rs`）在每次 session 读写时多一次 id 字符串化与一次 SHA-256，落在 S4 鉴权链的每请求路径上。
- 第 52 轮的热路径：`c8e83c69` 给每个 Task 信封加提交方 `request_id`（至多 128 字节，信封格式升到 5，`capabilities/task/src/durable/envelope/mod.rs`），落在 F1 与 F3 的提交与领取路径上；`10536025` 让 WebSocket 准入改读 `ClientIp`（`crates/kxed/src/protocol/ws/runtime.rs`）；`2cdfb3c2` 给每个出站回包加一次字节预算 acquire（`plugins/http-client/src/client/response.rs`）。
- 第 53 轮的热路径：`20650fea` 让进程出站预算的每个许可在释放时唤醒等预算的发送方（`crates/kxed/src/outbound/budget.rs` 的 `ProcessPermit`），落在 S9、S10、S15、S16 的出站帧写出路径上；第 54 轮改为只在有等待者时调用 `Notify::notify_one`，没有等待者时每帧多一次原子读。

本机 perf-smoke 对这些路径的观察见 [`518e3ffb` 记录](2026-10-12-518e3ffb-perf-smoke.md#证据边界命令进程判定之后的调用路径)。
