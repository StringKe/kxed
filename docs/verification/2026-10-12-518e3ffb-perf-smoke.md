# 2026-10-12 本机 perf-smoke

本记录收录工作区干净的 `518e3ffb` 上一次 `cargo xtask perf-smoke` 的结果。它是 `94bfab76`、`5728638a`、`204fda5e` 与 `46738a3e`（命令进程判定与 WebSocket 身份复查的间隔判断）之后的第一次本机性能测量。

| 项 | 结论 |
| --- | --- |
| perf-smoke | `PERF_SMOKE PASS`：3 轮 `kxed-gates --single-process` 都是 `GATES PASS`，没有 `FAIL_RATE`；`SURFACES PASS`，没有 `INFO rerun`；17 项比值与 S16 的两项预算都在 [BENCH 第 3.10 节](../BENCH.md#310-perf-smoke) 的上限内 |
| 与 `6be24bc7` 那次的差别 | S9、S10 的比值与 S16 每操作 CPU 高于 [`6be24bc7` 记录](2026-10-11-6be24bc7-perf-s4-plain-and-smoke.md)，本次运行前的主机负载也更高；S9、S10 仍低于第 3.10 节登记的单次样本最大值 2.3673 与 1.5966。只有一次运行，没有锚点交替，不能据此归属 |
| 没有覆盖 | S4-plain 的本机归属仍为 UNKNOWN，解除条件见 [BENCH「S4 下限的证据与复测」](../KNOWN-ISSUES.md#s4-floor)；本机放置下 `kxed-surfaces` 打印 `SURFACES THRESHOLDS UNKNOWN`，N=1 下限只在 AWS 参考环境判定 |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `518e3ffb`，工作区干净 |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核，与第 3.10 节校准画像相同；接 AC 电源 |
| 工具链 | rustc 1.98.1，release profile |
| 负载 | load average 运行前 6.25、5.48、5.54，运行后 9.10、10.12、8.69 |

## 结果

画像行为 `INFO machine profile SURFACES_HOST: Mac17,6/aarch64/18 vCPU/macos`，与校准画像一致。

| 比值 | 实测 | 上限 |
| --- | ---: | ---: |
| B1 | 0.0291 | 0.0437 |
| B2 | 1.3511 | 1.710 |
| B3 | 0.0584 | 0.0900 |
| F1 | 0.6651 | 0.824 |
| F1d | 42.4849 | 98.9 |
| S2-16K | 1.6026 | 2.303 |
| S1 | 5.4184 | 8.121 |
| S2 | 0.6044 | 1.615 |
| S3 | 0.9682 | 1.933 |
| S4-plain | 0.8848 | 1.588 |
| S5 | 1.1178 | 1.445 |
| S7 | 1.1596 | 1.466 |
| S9 | 2.0457 | 2.681 |
| S10 | 1.4597 | 1.846 |
| S13 | 0.3190 | 0.421 |
| S15 | 3.1409 | 4.081 |
| S25 | 1.0057 | 1.576 |

S16 每操作 CPU 中位数 66.87µs（上限 72.6），回执字节 326.29 B（上限 359）。

`6be24bc7` 那次的 S9 为 1.6992、S10 为 1.2055、S16 每操作 CPU 为 57.40µs，运行前 1 分钟负载 5.13；本次三项分别高 20.4%、21.1% 与 16.5%，S13 与 S15 低于那次。

## 证据边界：命令进程判定之后的调用路径

本节由原 BENCH 第 1.1 节并入，写的是本记录完成时的状态，之后以 [已知问题](../KNOWN-ISSUES.md#command-process-hot-path) 的对应行为准。

`94bfab76`、`5728638a`、`204fda5e` 给 `push`、`broadcast`、Resident 调用、`#[dispatch]` 与 `ctx.emit` 加了命令进程判定，`46738a3e` 给 WebSocket 身份检查加了间隔判断。`2ec097eb` 又改了 `ctx.emit` 的发布路径（`crates/kxed/src/assembly/durable_event/publication.rs`）、`broadcast` 改为返回 future（`crates/kxed/src/context/delivery.rs`），并新增路由级 `require_role`、`require_permission` layer（`crates/core/src/access/layer.rs`，每个受保护请求多一次 `Box::pin` 与一次授权读取），`0b7150fe` 改了 session 读写路径。之后第 49 至 54 轮落在每请求路径上的改动见 [`fac7c6e6` 记录](2026-10-12-fac7c6e6-aws-targeted.md#证据边界之后未测的改动)。本次 perf-smoke 只证明没有超过 BENCH 第 3.10 节放过 30% 至 50% 变化的上限。

- 不能归给负载的信号：同一次运行里 S13 从 0.3348 降到 0.3190，S15 从 3.2195 降到 3.1409。S9 与 S13 按同一次运行的 B0 归一而方向相反，S9 的升高不能只用 B0 漂移解释；升高的三项是这四个提交改到的路径。
- 不能归给代码的信号：S16 的 66.87µs 落在锚点 `0c223554` 校准 3 次的 62.99 至 69.27µs 之内，S9、S10 低于登记的单次样本最大值 2.3673 与 1.5966。
- 解除条件：在校准画像主机的干净 HEAD 上按 [锚点交替对照](../../benchmark/README.md#锚点交替对照) 把 HEAD 与 `0c223554` 交替 6 轮；S16 另在运行前 1 分钟 load average 不高于 5.13 时，用同一组环境变量在两个检出上各运行 3 次 `kxed-surfaces S16`，取每操作 CPU 中位数。S9 的 B0 归一比值与吞吐、S16 每操作 CPU 都显示 HEAD 比锚点慢不超过 5%，且 S10 比值中位数不高于 [第 35 轮锚点对照](2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md) 登记的 1.2549 的 1.05 倍时解除。
