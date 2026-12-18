---
name: bench-gate
description: "运行 release 性能与 N>=10 多进程门禁，按 benchmark/docs/BENCH.md 判定"
---
读取终端结果并提炼指标，不创建或提交原始日志、逐条输出副本或日志摘要文件。

每个 binary 覆盖的章节与成功标记只维护在 `benchmark/docs/BENCH.md` 第 5 节，门禁命令、所需环境变量与实例放置只维护在 `benchmark/README.md` 的「运行」与「实例放置」两节，按那里的清单逐项运行。改动只涉及某一类面时，按第 5 节的覆盖列选出对应 binary，未运行的门禁记 `UNKNOWN`。`cargo xtask verify-all` 的 bench 阶段只运行 `benchmark/docs/BENCH.md` 第 5 节列出的子集，完整本机门禁仍按本 skill 运行 `kxed-saturate all` 与 `kxed-surfaces all`。

## 证据规则

只有实际执行、与当前 revision、工作树、机器和命令对应的 release 结果才能判定 `PASS` 或 `FAIL`。阈值由 `benchmark/docs/BENCH.md` 维护，汇报写明配置、指标、退出码和限制。debug 数字、历史 artifact 或单对 socket benchmark 不能替代完整门禁。没有当前 revision 的运行证据时，性能状态是 `UNKNOWN`。

## 资产边界

`benchmark/` 直接链接当前产品代码，使用根工作区与 `Cargo.lock`，不另建替代运行时、传输原型或锁文件。N=1 与多实例使用相同的应用源码和 API。二进制入口见[运行命令](../../../benchmark/README.md#运行)。

[Resident 多进程验收](../../../benchmark/docs/BENCH.md#35-resident-多进程门禁)覆盖 R0 至 R15。常规测试启动三个 `kxed-resident-node` 进程。R10 与 R11 需要启用网络隔离的 Docker 或 SSH 放置环境。R12 至 R14 分别验证滚动重启、连续崩溃和自排空。R15 另需虚拟机暂停环境。真实应用进程的判据见[故障与恢复](../../../docs/maintainers/RELIABILITY.md)。

## 完成条件

`benchmark/docs/BENCH.md` 第 5 节清单中与本次改动相关的 binary 均运行完成，持久 Task 的 PostgreSQL、MySQL、Redis 与 Valkey 结果分别记录。输出逐项对照 `benchmark/docs/BENCH.md` 的阈值，汇报与原始输出一致，不向规范追加执行流水账。
