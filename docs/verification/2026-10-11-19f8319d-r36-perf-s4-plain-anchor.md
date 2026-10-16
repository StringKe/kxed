# 2026-10-11 本机 S4-plain 锚点对照

本记录按 [BENCH「S4 下限的证据与复测」](../../benchmark/README.md#锚点交替对照) 把工作区与锚点 `ce0ccf10` 交替各跑 3 次 `kxed-surfaces S3 S4`，预判 S4-plain 相对 `ce0ccf10` 的升幅归属。测量时工作区未提交，不满足 BENCH 写的工作区干净前提，结论只作预判，不解除 UNKNOWN。

| 项 | 结论 |
| --- | --- |
| S4-plain | `plain` / kxed 比值 3 次中位数：工作区 1.1471，锚点 1.1313，工作区高 1.4%，在 5% 以内；第 3.10 节上限 1.588 不变 |
| S3 | axum / kxed 比值 3 次中位数：工作区 1.0545，锚点 1.0734，工作区低 1.8% |
| 吞吐 | kxed S4 中位数工作区 131,907/s，锚点 129,919/s（1.015 倍）；kxed S3 中位数工作区 149,921/s，锚点 147,009/s（1.020 倍） |
| 解除 | 不解除：S4-plain 本机归属仍为 UNKNOWN，提交后在干净工作区按同一命令复测才解除；AWS 参考环境的 S3 与 S4 N=1 仍为 UNKNOWN |

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `19f8319d`：测量时第 36 轮改动尚未提交，工作区代码与该提交一致。BENCH 写的前提是工作区干净，这次不满足；与 `ed3439e9` 的差异是认证、session、authz、Fly 账户接线、Event 指标标签名、Task 测试与文档，没有改 `benchmark/`、HTTP 接入与 S4 鉴权链（session 读取、认证记录复查、路径授权）的执行路径。锚点：`ce0ccf10`，在独立 worktree `.claude/worktrees/mixed-loop` 里 `git checkout --detach ce0ccf10` 后用该 worktree 自己的 `target/` 构建，跑完切回 `52860df2` |
| 主机 | macOS，arm64，Mac17,6（Apple M5 Max），18 逻辑核，与第 3.10 节校准画像相同 |
| 工具链 | rustc 1.98.1，release profile |
| 构建 | 两个检出各运行 `cargo build --locked --release -p kxed-bench --bin kxed-surfaces` |

## 交替运行

每轮在各自检出目录运行 `KXED_SURFACES_N=1 KXED_SURFACES_SECS=2 KXED_SURFACES_REPS=3 KXED_BENCH_LAUNCHER=local ./target/release/kxed-surfaces S3 S4`；奇数轮先跑工作区，偶数轮先跑锚点。数值取每次 `SURFACE_SUMMARY` 的 `median_ops_per_second` 与 `ratio_vs_kxed`。

| 轮 | revision | S3 kxed /s | S3 axum / kxed | S4 kxed /s | S4 plain /s | S4-plain |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| 1 | 工作区 | 146,803 | 1.0765 | 129,732 | 149,726 | 1.1541 |
| 1 | `ce0ccf10` | 145,879 | 1.0739 | 129,192 | 146,157 | 1.1313 |
| 2 | `ce0ccf10` | 147,586 | 1.0657 | 129,963 | 147,123 | 1.1320 |
| 2 | 工作区 | 150,673 | 1.0418 | 131,907 | 151,316 | 1.1471 |
| 3 | 工作区 | 149,921 | 1.0545 | 133,490 | 152,068 | 1.1392 |
| 3 | `ce0ccf10` | 147,009 | 1.0734 | 129,919 | 145,950 | 1.1234 |

| 中位数 | 工作区 | `ce0ccf10` | 工作区 / 锚点 |
| --- | ---: | ---: | ---: |
| S4-plain | 1.1471 | 1.1313 | 1.014 |
| S3 axum / kxed | 1.0545 | 1.0734 | 0.982 |
| S4 kxed /s | 131,907 | 129,919 | 1.015 |
| S3 kxed /s | 149,921 | 147,009 | 1.020 |

S4-plain 的升幅来自 `plain` 一侧更快（工作区 151,316/s 对锚点 146,157/s），带鉴权链的 kxed 一侧没有变慢；同轮 S3 的 kxed 也快 2.0%。
