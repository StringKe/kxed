# 2026-09-29 慢盘与落盘延迟尖峰

持久 Task 在单次落盘停顿超过 `tasks.admission_timeout`（默认 1s）时，提交返回 `task storage commit outcome is unknown`，领取超过 `tasks.control_timeout`（默认 1s）时记为 Unavailable 并退避重试。停顿结束后进程无需重启即恢复，SIGSTOP 与 SIGKILL 同盘进程不影响其余进程。停顿低于 1s 只降低吞吐，不产生错误。

这与 Q13（AWS 单实例首轮 F1d/F2/F3 同时出现 `claim=1 finish=14 graph=2` 存储错误）的错误类别一致：秒级的实例外落盘停顿足以让 `kxed-gates --single-process` 的 F 门禁 FAIL。本记录复现了机制，Q13 当时实例上的停顿本身没有观测，仍为 UNKNOWN。

## 代码与环境

| 项 | 值 |
| --- | --- |
| 代码 | `f202cdd0` |
| binary | 在 `amazonlinux:2023` 构建容器内 `cargo build --release --locked -p kxed-bench --bins`；`kxed-gates` SHA-256 `ef9122669715f0be711569ea9b0cddf585789aef1d22544fb466e59eb789a903` |
| 运行容器 | 本轮专用特权容器 `kxed-task-c5`（OrbStack，`amazonlinux:2023`），结束后删除 |
| 慢盘 | 容器内 2 GiB 文件格式化为 ext4，loop 挂载到 `/slow`，`TMPDIR=/slow`；`fsfreeze -f` 与 `-u` 周期冻结，冻结期间写入阻塞在 D 状态 |

loop 文件位于容器 overlay 上，fsync 明显慢于实体盘，未冻结时 `kxed-gates` 的 F1d 与 F2 已低于门槛。本记录只比较有无冻结的差别，不评价绝对吞吐。

## kxed-gates 单实例

`TMPDIR=/slow kxed-gates --single-process` 各运行 3 次。

| 条件 | 结果 |
| --- | --- |
| 不冻结 | 3 次都完成全部测量，没有存储错误；F1d 868 到 1046/s、F2 接纳 395 到 725/s 低于门槛，来自 loop 盘的 fsync 速度 |
| 每 3s 冻结 1s | 3 次都在第一次冻结时中止：领取超过 1s 期限后释放租约并记 Unavailable（`abandoned Task store claim finished ... released=9 到 15`），随后一次提交返回 `task storage commit outcome is unknown`，F 门禁报 `framework measurement failed` |

## S11 单进程 worker

直接运行 `kxed-surfaces` 的 S11 kxed 模式 worker（`KXED_SURFACE_JOB`，16 条客户端，窗口 20s，SQLite 文件在 `/slow`），冻结从第 4s 开始持续 18s。

| 条件 | 冻结次数 | 完成 | 错误 | 框架 warn |
| --- | --- | --- | --- | --- |
| 不冻结 | 0 | 17391 | 0 | 0 |
| 冻结 300ms，间隔 2s | 8 | 17632 | 0 | 0 |
| 冻结 900ms，间隔 2s | 6 | 14208 | 0 | 0 |
| 冻结 1.5s，间隔 3s | 4 | 12893 | 0 | 1 次领取超期、释放租约并重试 |

1s 以下的停顿只降低吞吐。1.5s 停顿在单进程下只让后台领取超期，没有落到提交上。

## N=3 同盘进程与 crash、SIGSTOP

3 个 S11 worker 同时运行在 `/slow` 上，各用自己的 SQLite 文件；冻结 1.5s、间隔 3s，共 4 次。第 8s 对 worker 2 发 SIGSTOP，3s 后 SIGCONT；第 14s 对 worker 3 发 SIGKILL。

| 进程 | 退出 | 完成 | 错误 | 首个错误 |
| --- | --- | --- | --- | --- |
| worker 1 | 0 | 9074 | 17 | `task storage commit outcome is unknown` |
| worker 2（SIGSTOP 3s） | 0 | 8679 | 7 | 同上 |
| worker 3（SIGKILL） | 137 | 无输出 | 无输出 | 无 |

3 个进程争用同一块盘时，1.5s 停顿会让提交超过 1s 的接纳期限，调用方收到提交结果未知。冻结结束后两个存活进程继续完成提交，直到窗口结束，没有进程卡死或需要重启。被冻结的进程恢复后正常退出，被杀进程不影响其余进程。

## 结论

- 提交与领取的错误都是有界失败，类别与期限符合 `docs/CONFIGURATION.md` 中 `tasks.admission_timeout`、`tasks.control_timeout` 的合同，恢复不需要重启。
- `CommitUnknown` 表示提交可能已经落盘，调用方需要按幂等键或 id 查询后再决定是否重提，不能当作未提交。
- 需要在秒级落盘停顿下保持提交成功的部署，可以调大 `tasks.admission_timeout`（上限 60s），代价是调用方等待更久。
