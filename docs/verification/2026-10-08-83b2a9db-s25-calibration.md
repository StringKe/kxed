# 2026-10-08 本机 83b2a9db S25 比值上限校准与 S16 每事件预算

本记录收录 [BENCH 第 3.10 节](../BENCH.md#310-perf-smoke) 中 S25 比值上限所依据的 3 次连续运行，以及 Livecell 宿主改用 `LivecellRuntime::handle_encoded` 之后同一批运行里的 S16 每事件预算。

| 项 | 结论 |
| --- | --- |
| S25 上限 | 2.000 -> 1.576（中位数 1.0510 乘 1.5） |
| S16 预算 | 3 次 `cpu_us_per_op` 中位数 57.75、57.50、57.67µs，均低于 75µs 上限；`morph_bytes_per_event` 约 326.9 B，低于 359 B |
| 3 次运行的结局 | 3 次都打印 `SURFACES PASS`，没有 `SURFACE_FAIL` |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `83b2a9db`，工作区含第 11 轮未提交改动：`kxed-surfaces` 新增 S25，Livecell 命令收尾只编码一次，`kxed-plugin-livecell` 的 HTTP、WebSocket 与跨节点转发改用 `handle_encoded`，以及同批的错误分类、预检、i18n 与 wire golden 改动 |
| 主机 | macOS，arm64，Apple M5 Max（Mac17,6），18 逻辑核 |
| 工具链 | rustc 1.98.1 |
| 命令 | release 构建 `kxed-surfaces` 后连续 3 次只跑 S3、S25、S16，环境变量与 `cargo xtask perf-smoke` 的面阶段相同；没有跑完整 perf-smoke |
| 时间 | 3 次在 22:26 至 22:36（本机 +04 时区）之间，每次约 198 秒 |
| 主机负载 | 运行期间没有本会话的其他构建；3 次结束时 1 分钟 load average 为 5.35、4.35、4.51，其他会话的负载没有逐次采样，记 UNKNOWN |

## 比值

比值方向为「axum 对照 / kxed」，取 `SURFACE_SUMMARY` 的 `ratio_vs_kxed`。

| 比值 | 第 1 次 | 第 2 次 | 第 3 次 | 中位数 | 上限 |
| --- | ---: | ---: | ---: | ---: | ---: |
| S25 | 1.0441 | 1.0713 | 1.0510 | 1.0510 | 1.576（新定） |
| S3 | 1.0453 | 1.0420 | 1.0769 | 1.0453 | 1.636（不变） |

S3 与 S25 同轮比值接近，说明 4KiB 请求体与在途预算计量在 kxed 公共 HTTP 路径之外没有带来可分辨的额外比值。

## 吞吐与 S16 预算

| 面 | 第 1 次 | 第 2 次 | 第 3 次 |
| --- | ---: | ---: | ---: |
| S3 kxed 中位数 | 151,540/s | 150,193/s | 146,150/s |
| S25 kxed 中位数 | 139,610/s | 135,605/s | 139,074/s |
| S16 kxed 中位数 | 110,987/s | 111,399/s | 110,579/s |
| S16 `cpu_us_per_op` | 57.75 | 57.50 | 57.67 |
| S16 `morph_bytes_per_event` | 326.88 | 326.89 | 326.87 |

改动前最近几次 verify-all 的 perf-smoke 里，S16 `cpu_us_per_op` 为 59.25（`5acc4b23`）、60.05（`ca70bcb7`）、63.51（`d12a3841`）。两组数据来自不同主机负载与不同运行方式（verify-all 的 release 阶段跑完整冒烟），差值不能归给本轮改动；改动在 AWS 参考环境下的 S16 N=1 吞吐仍是 UNKNOWN，解除条件见 [已知问题](../KNOWN-ISSUES.md) 的 `livecell-s16-residual-cost`。

## 命令

```bash
cargo build --locked --release -p kxed-bench --bin kxed-gates --bin kxed-surfaces
KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_SURFACES_REPS=3 KXED_BENCH_LAUNCHER=local \
  target/release/kxed-surfaces S3 S25 S16
```
