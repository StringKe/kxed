---
type: skills
name: bench-gate
description: 运行 release 性能与 N>=10 多进程门禁，按 docs/BENCH.md 判定并保存独立验收记录
---

读取终端结果并提炼指标，不创建或提交原始日志、逐条输出副本或日志摘要文件。

门禁命令、每个 binary 覆盖的章节、所需环境变量与成功标记只维护在 `docs/BENCH.md` 第 5 节，按那里的清单逐项运行。改动只涉及某一类面时，按该节的覆盖列选出对应 binary，未运行的门禁记 `UNKNOWN`。`cargo xtask verify-all` 的 bench 阶段只运行 `docs/BENCH.md` 第 1.1 节列出的子集，完整本机门禁仍按本 skill 运行 `kxed-saturate all` 与 `kxed-surfaces all`。

## 证据规则

只有实际执行、与当前 revision、工作树、机器和命令对应的 release 结果才能判定 `PASS` 或 `FAIL`。阈值由 `docs/BENCH.md` 维护，实际结果按 `docs/verification/README.md` 汇总配置、指标、退出码和限制，并登记到其索引。debug 数字、历史 artifact 或单对 socket benchmark 不能替代完整门禁。没有当前 revision 的运行证据时，性能状态是 `UNKNOWN`。

## 资产边界

`benchmark/` 直接链接当前产品代码，属于根 workspace 并使用根 `Cargo.lock`。它不保存替代 runtime、传输原型或第二份 lockfile。N=1 与 N>1 使用同一应用源码和 API。bin 入口与用途见 `benchmark/README.md` 的 binary 表；Resident 多进程 harness 覆盖 R0-R10（3 个真实 `kxed-resident-node` 进程，R10 只在 docker 放置下运行，见 `docs/BENCH.md` 第 3.5 节）。

## Done means

`docs/BENCH.md` 第 5 节清单中与本次改动相关的 binary 均运行完成，持久 Task 的 PostgreSQL、MySQL、Redis 与 Valkey 结果分别记录。输出逐项对照 `docs/BENCH.md` 的阈值，验收记录与原始输出一致，不向规范追加执行流水账。
