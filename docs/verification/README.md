# 验收记录

各场景当前的性能数字与来源汇总在 [当前性能结果](../PERFORMANCE.md)。本目录保存与具体 revision、环境和命令绑定的验证结果。结果不随后续提交自动更新，也不替代 [验收规范](../BENCH.md) 或 [本地门禁](../../CONTRIBUTING.md#本地门禁)。

[benchmark README](../../benchmark/README.md) 说明测试配置与运行方法，不保存结果。记录的命名规则与代码身份写法见 [贡献指南的文档维护](../../CONTRIBUTING.md#文档维护)。下面的索引按记录种类分节，每节内按日期从新到旧排列。

## 状态词汇

| 词 | 含义 |
| --- | --- |
| `PASS` | 已测通过，只适用于该记录声明的运行 |
| `FAIL` | 已测失败；修复后写成 `FAIL -> PASS` 并写出修复提交或后续记录 |
| `SKIP` | 检查不适用 |
| `UNKNOWN` | 缺少证据：没有运行、缺运行条件或数据无效；之后补跑通过写成 `UNKNOWN -> PASS` 并链到补跑记录 |
| `INFO` | 只报告、不参与判定的测量 |

存在间歇失败时保留全部相关样本和未解决原因，不能用一次通过覆盖失败。

收口记录的「未运行」表对照 `cargo xtask services rounds --list` 逐轮列出真实库轮次：`--affected <上一份收口记录的代码身份>` 选出而没有运行的轮次记 `UNKNOWN`，没被选出的记 `SKIP`，各写理由，规则见 [本地测试服务](../../CONTRIBUTING.md#本地测试服务)。

## 记录必含字段

- 代码身份：被验证的提交，以及运行时工作树是否干净。集成时 fixup 并回、rebase 过的，另写一行「收口身份」，取 rebase 后推送的提交，下一轮 `--affected` 以它为起点；rebase 前的本地提交只作运行说明。
- 环境：操作系统、架构、CPU 与逻辑核数、内存、`rustc` 与 `cargo` 版本；外部服务的镜像与版本。
- 命令：完整的构建与运行命令、影响结果的环境变量、运行日期与退出码。
- 负载规模：实例数、并发数、测量窗口或完成数量、重复次数与聚合方式；性能表以同条件的 N=1 为基准给出相对倍数。
- 结果：关键指标、门槛与判定；内存与 CPU 写明统计对象是否包含控制进程、数据库与客户端。运行了 `browser-regression` 的记录写出它打印的 `MORPH_RATIO` 行与当时的 load average，[BENCH](../BENCH.md) S22 的灵敏度按这些读数估算。
- 限制：主机负载、CPU 调频、容器或 VM 限额等会影响比较的条件，以及没有运行或没有结论的项。

仓库不保存原始日志、逐条输出副本或日志摘要文件，也不以本机临时路径替代结果说明。记录描述实验条件、结果及限制，不记录开发任务清单、逐次编辑过程或计划。历史命令和名称保持执行时原文，当前用法由对应指南维护。

## verify-all 运行

| 日期 | 代码身份 | 结果计数 |
| --- | --- | --- |
| [2026-10-12 本机 d6784d5e verify-all](2026-10-12-d6784d5e-verify-all.md) | `d6784d5e` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 本机 d12a3841 verify-all](2026-10-08-d12a3841-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `d12a3841` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 本机 5acc4b23 verify-all](2026-10-08-5acc4b23-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `5acc4b23` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 本机 ca70bcb7 verify-all](2026-10-08-ca70bcb7-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `ca70bcb7` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-07 本机 e3868034 verify-all](2026-10-07-e3868034-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `e3868034` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-07 本机 de6dbb69 verify-all](2026-10-07-de6dbb69-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `de6dbb69` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-07 本机 a7edde7c verify-all](2026-10-07-a7edde7c-verify-all-release.md) | `a7edde7c` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-07 本机 ba54b834 verify-all](2026-10-07-ba54b834-verify-all-gate-release-deploy-services-up-rounds-fuzz.md) | `ba54b834` | PASS 0，FAIL 0，UNKNOWN 0 |

## 其他 verify-all 局部运行

这些局部运行不含 gate 与 release，也不是只跑 readme-consumer。

| 日期 | 代码身份 | 结果计数 |
| --- | --- | --- |
| [2026-10-07 本机 a7edde7c verify-all](2026-10-07-a7edde7c-verify-all-deploy.md) | `a7edde7c` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-06 本机 79f30677 verify-all](2026-10-06-79f30677-verify-all.md) | `79f30677` | PASS 1，FAIL 0，UNKNOWN 0 |

## readme-consumer 局部运行

这些运行只含 readme-consumer，其余阶段 SKIP，不是完整 verify-all；每份都是 PASS 1，FAIL 0，UNKNOWN 0，SKIP 8。

| 日期 | 代码身份 | 结果计数 |
| --- | --- | --- |
| [2026-10-22 本机 46c474fc verify-all](2026-10-22-46c474fc-verify-all-readme-consumer.md) | `46c474fc` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-21 本机 87dc4828 verify-all](2026-10-21-87dc4828-verify-all-readme-consumer.md) | `87dc4828` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-21 本机 b136d6c6 verify-all](2026-10-21-b136d6c6-verify-all-readme-consumer.md) | `b136d6c6` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-21 本机 2326c811 verify-all](2026-10-21-2326c811-verify-all-readme-consumer.md) | `2326c811` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-21 本机 981ecfaa verify-all](2026-10-21-981ecfaa-verify-all-readme-consumer.md) | `981ecfaa` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-21 本机 a492ff4a verify-all](2026-10-21-a492ff4a-verify-all-readme-consumer.md) | `a492ff4a` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-21 本机 2b4df4d9 verify-all](2026-10-21-2b4df4d9-verify-all-readme-consumer.md) | `2b4df4d9` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-20 本机 afd7d902 verify-all](2026-10-20-afd7d902-verify-all-readme-consumer.md) | `afd7d902` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-20 本机 b1c007df verify-all](2026-10-20-b1c007df-verify-all-readme-consumer.md) | `b1c007df` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-20 本机 ccdea840 verify-all](2026-10-20-ccdea840-verify-all-readme-consumer.md) | `ccdea840` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-20 本机 cfee9686 verify-all](2026-10-20-cfee9686-verify-all-readme-consumer.md) | `cfee9686` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-20 本机 d6e09d29 verify-all](2026-10-20-d6e09d29-verify-all-readme-consumer.md) | `d6e09d29` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-20 本机 28584338 verify-all](2026-10-20-28584338-verify-all-readme-consumer.md) | `28584338` | PASS 0，FAIL 0，UNKNOWN 0 |

此前还有 31 份同类运行。2026-10-19：[753c6cb9](2026-10-19-753c6cb9-verify-all-readme-consumer.md)、[ae88f4a2](2026-10-19-ae88f4a2-verify-all-readme-consumer.md)、[42657a83](2026-10-19-42657a83-verify-all-readme-consumer.md)、[eba856e8](2026-10-19-eba856e8-verify-all-readme-consumer.md)、[0e3f98c5](2026-10-19-0e3f98c5-verify-all-readme-consumer.md)。2026-10-18：[c134ed26](2026-10-18-c134ed26-verify-all-readme-consumer.md)、[06c8e7c0](2026-10-18-06c8e7c0-verify-all-readme-consumer.md)、[bb22d6d7](2026-10-18-bb22d6d7-verify-all-readme-consumer.md)、[f76d3acf](2026-10-18-f76d3acf-verify-all-readme-consumer.md)、[dc37e698](2026-10-18-dc37e698-verify-all-readme-consumer.md)、[d15bd591](2026-10-18-d15bd591-verify-all-readme-consumer.md)。2026-10-17：[aec36ffc](2026-10-17-aec36ffc-verify-all-readme-consumer.md)、[fda16125](2026-10-17-fda16125-verify-all-readme-consumer.md)、[69cbb17f](2026-10-17-69cbb17f-verify-all-readme-consumer.md)、[debe406c](2026-10-17-debe406c-verify-all-readme-consumer.md)。2026-10-16：[d9292c2b](2026-10-16-d9292c2b-verify-all-readme-consumer.md)、[a2c67b40](2026-10-16-a2c67b40-verify-all-readme-consumer.md)、[c1aac093](2026-10-16-c1aac093-verify-all-readme-consumer.md)、[eb3ca143](2026-10-16-eb3ca143-verify-all-readme-consumer.md)、[edc9e671](2026-10-16-edc9e671-verify-all-readme-consumer.md)、[c75f1c88](2026-10-16-c75f1c88-verify-all-readme-consumer.md)、[0d1a59b2](2026-10-16-0d1a59b2-verify-all-readme-consumer.md)。2026-10-15：[c18536d5](2026-10-15-c18536d5-verify-all-readme-consumer.md)、[3afca9d2](2026-10-15-3afca9d2-verify-all-readme-consumer.md)、[47980d6d](2026-10-15-47980d6d-verify-all-readme-consumer.md)、[c7b428b4](2026-10-15-c7b428b4-verify-all-readme-consumer.md)、[67b2b880](2026-10-15-67b2b880-verify-all-readme-consumer.md)、[4cfa17b4](2026-10-15-4cfa17b4-verify-all-readme-consumer.md)、[c22f6dcd](2026-10-15-c22f6dcd-verify-all-readme-consumer.md)、[6d1399ce](2026-10-15-6d1399ce-verify-all-readme-consumer.md)、[229fac3b](2026-10-15-229fac3b-verify-all-readme-consumer.md)。

## 收口、门禁与真实库轮次

| 日期 | 代码身份 | 结果计数 |
| --- | --- | --- |
| [2026-10-23 本机 d4217a26 BACKLOG goal 收尾：完整 gate、全部真实库轮次与后端、故障场景、界面走查与批内运行](2026-10-23-d4217a26-goal-backlog.md) | 代码身份 `d4217a26` | PASS 120，FAIL 0，UNKNOWN 5 |
| [2026-10-23 本机 3e7598cd Task 存储故障用例与 Task、Resident、Event、Cache 轮次的全后端补跑](2026-10-23-3e7598cd-task-storage-faults.md) | 代码身份 `3e7598cd` | PASS 26，FAIL 0，UNKNOWN 21 |
| [2026-10-22 本机 359ed484 TiDB 上的时钟跳变、冻结、黑洞与存储中断轮次，以及 sqlx-core 补丁判据](2026-10-22-359ed484-sql-backend-rounds.md) | 代码身份 `359ed484` | PASS 12，FAIL 0，UNKNOWN 2 |
| [2026-10-22 本机命名统一第 93 轮审计确认的日志丢行命名与三条命名问题修复后定向验证](2026-10-22-46c474fc-naming-r93-fixes.md) | 代码身份 `46c474fc` | PASS 10，FAIL 0，UNKNOWN 1 |
| [2026-10-21 本机命名统一第 ah 批推送前审查确认的 6 条问题修复后定向验证](2026-10-21-87dc4828-naming-ah-fixes.md) | 代码身份 `87dc4828` | PASS 10，FAIL 0，UNKNOWN 4 |
| [2026-10-21 本机命名统一第 ah 批 ceba93cc 合入后完整 gate、release 定向步骤与真实库轮次](2026-10-21-ceba93cc-naming-ah.md) | 代码身份 `ceba93cc` | PASS 27，FAIL 0，UNKNOWN 6 |
| [2026-10-21 本机命名统一第 ag 批推送前审查确认的 12 条问题修复后定向验证](2026-10-21-0fc9d13f-naming-ag-fixes.md) | 代码身份 `0fc9d13f` | PASS 16，FAIL 0，UNKNOWN 2 |
| [2026-10-21 本机命名统一第 ag 批 927ef98b 合入后完整 gate、release 定向步骤与真实库轮次](2026-10-21-927ef98b-naming-ag.md) | 代码身份 `927ef98b` | PASS 26，FAIL 0，UNKNOWN 8 |
| [2026-10-21 本机命名统一第 af 批推送前审查确认的 2 条 medium 修复后定向验证](2026-10-21-5ce10063-naming-af-fixes.md) | 代码身份 `5ce10063` | PASS 11，FAIL 0，UNKNOWN 1 |
| [2026-10-21 本机命名统一第 af 批 a11dc5bf 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-21-a11dc5bf-naming-af.md) | 代码身份 `a11dc5bf` | PASS 30，FAIL 0，UNKNOWN 11 |
| [2026-10-21 本机命名统一第 ae 批推送前审查确认的 4 条 medium 修复后定向验证](2026-10-21-6a64cf4c-naming-ae-fixes.md) | 代码身份 `6a64cf4c` | PASS 19，FAIL 0，UNKNOWN 3 |
| [2026-10-21 本机命名统一第 ae 批 7924375d 合入后完整 gate、release 定向步骤、真实库轮次、多进程场景与界面走查](2026-10-21-7924375d-naming-ae.md) | 代码身份 `7924375d` | PASS 47，FAIL 0，UNKNOWN 12 |
| [2026-10-21 本机命名统一第 ad 批推送前审查确认的 11 条问题修复后定向验证](2026-10-21-51a0c578-naming-ad-fixes.md) | 代码身份 `51a0c578` | PASS 27，FAIL 0，UNKNOWN 3 |
| [2026-10-21 本机命名统一第 ad 批 2f3d799f 合入后完整 gate、release 定向步骤、真实库轮次、多进程场景与界面走查](2026-10-21-2f3d799f-naming-ad.md) | 代码身份 `2f3d799f` | PASS 38，FAIL 0，UNKNOWN 12 |
| [2026-10-21 本机命名统一第 ac 批推送前审查确认的 10 条问题修复后定向验证](2026-10-21-5e80ac40-naming-ac-fixes.md) | 代码身份 `5e80ac40` | PASS 27，FAIL 0，UNKNOWN 3 |
| [2026-10-21 本机命名统一第 ac 批 274fd283 合入后完整 gate、release 定向步骤、真实库轮次、多进程场景与界面走查](2026-10-21-274fd283-naming-ac.md) | 代码身份 `274fd283` | PASS 44，FAIL 0，UNKNOWN 12 |
| [2026-10-20 本机命名统一第 ab 批 79c7087b 合入后完整 gate、release 定向步骤、真实库轮次、多进程场景与界面走查](2026-10-20-79c7087b-naming-ab.md) | 代码身份 `79c7087b` | PASS 44，FAIL 0，UNKNOWN 8 |
| [2026-10-20 本机命名统一第 aa 批 0f3cd914 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-20-0f3cd914-naming-aa.md) | 代码身份 `0f3cd914` | PASS 48，FAIL 0，UNKNOWN 8 |
| [2026-10-20 本机命名统一第 z 批 fa5981d9 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-20-fa5981d9-naming-z.md) | 代码身份 `fa5981d9` | PASS 45，FAIL 0，UNKNOWN 8 |
| [2026-10-20 本机命名统一第 y 批 f48c83e3 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-20-f48c83e3-naming-y.md) | 代码身份 `f48c83e3` | PASS 46，FAIL 0，UNKNOWN 8 |
| [2026-10-20 本机命名统一第 x 批 ccd2faad 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-20-ccd2faad-naming-x.md) | 代码身份 `ccd2faad` | PASS 52，FAIL 0，UNKNOWN 8 |
| [2026-10-20 本机命名统一第 w 批 c257bae2 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-20-c257bae2-naming-w.md) | 代码身份 `c257bae2` | PASS 46，FAIL 0，UNKNOWN 9 |
| [2026-10-19 本机命名统一第 v 批 074f8a4e 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-19-074f8a4e-naming-v.md) | 代码身份 `074f8a4e` | PASS 51，FAIL 0，UNKNOWN 10 |
| [2026-10-19 本机命名统一第 u 批 49a56476 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-19-49a56476-naming-u.md) | 代码身份 `49a56476` | PASS 52，FAIL 0，UNKNOWN 9 |
| [2026-10-19 本机命名统一第 t 批 086c7b44 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-19-086c7b44-naming-t.md) | 代码身份 `086c7b44` | PASS 56，FAIL 0，UNKNOWN 11 |
| [2026-10-19 本机命名统一第 s 批 0c8b1625 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-19-0c8b1625-naming-s.md) | 代码身份 `0c8b1625` | PASS 57，FAIL 0，UNKNOWN 9 |
| [2026-10-19 本机命名统一第 r 批 22cdba39 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-19-22cdba39-naming-r.md) | 代码身份 `22cdba39` | PASS 54，FAIL 0，UNKNOWN 8 |
| [2026-10-18 本机命名统一第 q 批 811ebe5f 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-18-811ebe5f-naming-q.md) | 代码身份 `811ebe5f` | PASS 56，FAIL 0，UNKNOWN 9 |
| [2026-10-18 本机命名统一第 p 批 e0544ac7 合入后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-18-e0544ac7-naming-p.md) | 代码身份 `e0544ac7` | PASS 45，FAIL 1，UNKNOWN 9 |
| [2026-10-18 本机命名统一第 n 批与第 o 批 431b021c 合并后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-18-431b021c-naming-no.md) | 代码身份 `431b021c` | PASS 48，FAIL 0，UNKNOWN 6 |
| [2026-10-18 本机命名统一第 m 批 f9848c3a 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-18-f9848c3a-naming-m.md) | 代码身份 `f9848c3a` | PASS 43，FAIL 0，UNKNOWN 5 |
| [2026-10-18 本机命名统一第 l 批 17bb7bee 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-18-17bb7bee-naming-l.md) | 代码身份 `17bb7bee` | PASS 43，FAIL 0，UNKNOWN 4 |
| [2026-10-18 本机命名统一第 k 批 1e886bc9 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-18-1e886bc9-naming-k.md) | 代码身份 `7ec720c0` | PASS 44，FAIL 1，UNKNOWN 5 |
| [2026-10-18 本机命名统一第 k 批 7ec720c0 合入时的定向检查、真实库轮次、fly-cluster 与 LEAK 复跑](2026-10-18-7ec720c0-naming-k-merge.md) | 收口身份 `7ec720c0` | PASS 21，FAIL 0，UNKNOWN 3 |
| [2026-10-17 本机命名统一第 j 批 fe36c15b 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-17-fe36c15b-naming-j.md) | 收口身份 `ff8eeeae` | PASS 34，FAIL 0，UNKNOWN 8 |
| [2026-10-17 本机命名统一第 i 批 58cf2f45 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-17-58cf2f45-naming-i.md) | `f50c53ca` 上运行 gate、release、轮次与走查 | PASS 40，FAIL 0，UNKNOWN 9 |
| [2026-10-17 本机命名统一第 i 批 bc12a8f2 合入时的定向检查、browser-regression 与 LEAK 复跑](2026-10-17-bc12a8f2-naming-i-merge.md) | `bc12a8f2` | PASS 20，FAIL 0，UNKNOWN 5 |
| [2026-10-17 本机命名统一第 h 批 0b371a0c 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-17-0b371a0c-naming-h.md) | `0b371a0c` | PASS 40，FAIL 0，UNKNOWN 10 |
| [2026-10-17 本机命名统一第 g 批 75a1d674 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-17-75a1d674-naming-g.md) | `75a1d674` | PASS 41，FAIL 0，UNKNOWN 9 |
| [2026-10-16 本机命名统一第 f 批 a0082c6e 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-16-a0082c6e-naming-f.md) | `a0082c6e` | PASS 36，FAIL 0，UNKNOWN 4 |
| [2026-10-16 本机命名统一第 e 批 9bde6d58 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-16-9bde6d58-naming-e.md) | `9bde6d58` | PASS 36，FAIL 0，UNKNOWN 4 |
| [2026-10-16 本机命名统一第 e 批非 live 字段随提交动作送达的定向验证](2026-10-16-5d649330-naming-e-submit.md) | 基于 `5d649330` | PASS 7，FAIL 0，UNKNOWN 1 |
| [2026-10-16 本机命名统一第 d 批 3dd22621 集成后完整 gate、release 定向步骤、真实库轮次与界面走查](2026-10-16-3dd22621-naming-d.md) | `3dd22621` | PASS 35，FAIL 0，UNKNOWN 4 |
| [2026-10-16 本机命名统一第 r65 批 2e4b7b85 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-16-2e4b7b85-naming-r65.md) | `2e4b7b85` | PASS 27，FAIL 0，UNKNOWN 11 |
| [2026-10-16 本机命名统一第 c 批 f0482c3f 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-16-f0482c3f-naming-c.md) | `f0482c3f` | PASS 23，FAIL 0，UNKNOWN 11 |
| [2026-10-16 本机命名统一第 b 批 56fa3a56 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-16-56fa3a56-naming-b.md) | `56fa3a56` | PASS 28，FAIL 1，UNKNOWN 10 |
| [2026-10-16 本机命名统一第 a 批 204252d4 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-16-204252d4-naming-a.md) | `204252d4` | PASS 26，FAIL 0，UNKNOWN 9 |
| [2026-10-15 本机第 63 轮 807d8616 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-807d8616-r63.md) | `807d8616` | PASS 21，FAIL 0，UNKNOWN 10 |
| [2026-10-15 本机第 62 轮 68e31903 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-68e31903-r62.md) | `68e31903` | PASS 28，FAIL 1，UNKNOWN 10 |
| [2026-10-15 本机第 61 轮 1644daa9 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-1644daa9-r61.md) | `1644daa9` | PASS 26，FAIL 0，UNKNOWN 9 |
| [2026-10-15 本机第 60 轮 7e42aac5 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-7e42aac5-r60.md) | `7e42aac5` | PASS 26，FAIL 0，UNKNOWN 8 |
| [2026-10-15 本机第 59 轮 467042c2 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-467042c2-r59.md) | `467042c2` | PASS 31，FAIL 0，UNKNOWN 6 |
| [2026-10-15 本机第 58 轮 45435e6d 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-45435e6d-r58.md) | `45435e6d` | PASS 29，FAIL 0，UNKNOWN 6 |
| [2026-10-15 本机第 57 轮 4af3cc30 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-4af3cc30-r57.md) | `4af3cc30` | PASS 28，FAIL 0，UNKNOWN 6 |
| [2026-10-15 本机第 56 轮 9ca8f9bf 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-9ca8f9bf-r56.md) | `9ca8f9bf` | PASS 23，FAIL 0，UNKNOWN 4 |
| [2026-10-15 本机第 55 轮 decd6d44 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-decd6d44-r55.md) | `decd6d44` | PASS 26，FAIL 0，UNKNOWN 5 |
| [2026-10-15 本机第 54 轮 be9c220c 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-be9c220c-r54.md) | `be9c220c` | PASS 26，FAIL 1，UNKNOWN 5 |
| [2026-10-15 本机第 53 轮 ece18af8 集成后完整 gate、release 定向步骤与真实库轮次](2026-10-15-ece18af8-r53.md) | `ece18af8` | PASS 23，FAIL 0，UNKNOWN 8 |
| [2026-10-14 本机第 52 轮 b373b681 集成后完整 gate 与真实库轮次](2026-10-14-b373b681-r52.md) | `b373b681` | PASS 21，FAIL 0，UNKNOWN 9 |
| [2026-10-14 本机第 51 轮 9b5d6968 集成后完整 gate 与真实库轮次](2026-10-14-9b5d6968-r51.md) | `9b5d6968` | PASS 20，FAIL 0，UNKNOWN 8 |
| [2026-10-14 本机 TiDB 上 Cron occurrence 在 drain 中被重跑 34fad653](2026-10-14-34fad653-tidb-cron-drain.md) | `34fad653` | PASS 15，FAIL 0，UNKNOWN 0 |
| [2026-10-14 本机第 50 轮修复 58aaa161 集成后完整 gate 与真实库轮次](2026-10-14-58aaa161-r50-fix.md) | `58aaa161` | PASS 23，FAIL 0，UNKNOWN 7 |
| [2026-10-14 本机第 50 轮 8fd2a6ca 集成后完整 gate 与真实库轮次](2026-10-14-8fd2a6ca-r50.md) | `8fd2a6ca` | PASS 18，FAIL 0，UNKNOWN 6 |
| [2026-10-14 本机第 50 轮 G8 维护文件、教程测试与 release 三步 a4da2aa8](2026-10-14-a4da2aa8-r50-g8-reliability.md) | `a4da2aa8` | PASS 24，FAIL 0，UNKNOWN 3 |
| [2026-10-14 本机第 49 轮 R 段 d74d980b 集成后完整 gate 与真实库轮次](2026-10-14-d74d980b-r49-wave-r.md) | `d74d980b` | PASS 15，FAIL 0，UNKNOWN 4 |
| [2026-10-13 本机第 49 轮 R 段 62c0b003 完整 gate](2026-10-13-62c0b003-r49-wave-r.md) | `62c0b003` | PASS 6，FAIL 0，UNKNOWN 3 |
| [2026-10-13 本机第 49 轮 B 段 071d8120 完整 gate 与真实库轮次](2026-10-13-071d8120-r49-wave-b.md) | `071d8120` | PASS 30，FAIL 0，UNKNOWN 5 |
| [2026-10-13 本机第 49 轮 A 段补集成 aeefa164 完整 gate 与真实库轮次](2026-10-13-aeefa164-r49-wave-a2.md) | `aeefa164` | PASS 26，FAIL 0，UNKNOWN 6 |
| [2026-10-13 本机第 49 轮 A 段 33a6d170 完整 gate](2026-10-13-33a6d170-r49-wave-a.md) | `33a6d170` | PASS 17，FAIL 0，UNKNOWN 2 |
| [2026-10-13 本机 bd0b060b 完整 gate 与 task-sql 轮次](2026-10-13-bd0b060b-gate.md) | `bd0b060b` | PASS 6，FAIL 0，UNKNOWN 1 |
| [2026-10-13 本机第 48 轮收口定向验证](2026-10-13-d38895c5-r48-closeout.md) | `696b6d77` 之后 `73c3b589` 至 `d38895c5` 的 14 个提交 | PASS 34，FAIL 0，UNKNOWN 5 |
| [2026-10-13 本机 906f337c 完整 gate](2026-10-13-906f337c-gate.md) | `906f337c` | PASS 18，FAIL 0，UNKNOWN 2 |
| [2026-10-13 本机第 47 轮第二波文档收口定向验证](2026-10-13-27796875-r47-docs.md) | `2cd8a6e8` 之后 `7228897d` 至 `27796875` 的 10 个提交 | PASS 17，FAIL 0，UNKNOWN 4 |
| [2026-10-13 本机第 47 轮第一波收口定向验证](2026-10-13-b8f4f37f-r47-closeout.md) | `b8f4f37f` | PASS 47，FAIL 0，UNKNOWN 4 |
| [2026-10-12 本机第 44 轮收口定向验证](2026-10-12-b9cb743b-r44-closeout.md) | `9f30bfb2` 之后 `ddd3129f` 至 `b9cb743b` 的 15 个提交 | PASS 64，FAIL 0，UNKNOWN 16 |
| [2026-10-12 本机第 43 轮收口定向验证](2026-10-12-3ac7bfa3-r43-closeout.md) | `529302a0` 之后 `7e441031` 至 `3ac7bfa3` 的 24 个提交 | PASS 53，FAIL 0，UNKNOWN 14 |
| [2026-10-12 本机第 42 轮收口定向验证](2026-10-12-7f03383b-r42-closeout.md) | `a12dc47e` 之后 `13da3ba2` 至 `7f03383b` 的 18 个提交加建档后的 `da496dcc` | PASS 64，FAIL 0，UNKNOWN 18 |
| [2026-10-11 本机第 41 轮收口定向验证](2026-10-12-9b5a7467-r41-closeout.md) | `7e8fb59c` 之后 `daa93bf3` 至 `9b5a7467` 的 21 个提交 | PASS 53，FAIL 1，UNKNOWN 17 |
| [2026-10-11 本机第 40 轮收口定向验证](2026-10-11-569be9a1-r40-closeout.md) | `8f66129e` 之后到 `569be9a1` 的 14 个提交 | PASS 36，FAIL 0，UNKNOWN 16 |
| [2026-10-11 本机运维命令层收口定向验证](2026-10-11-40f4b1b5-artisan-closeout.md) | `535326fa` 之后 `c2276880` 至 `40f4b1b5` 的 6 个提交 | PASS 50，FAIL 0，UNKNOWN 8 |
| [2026-10-11 本机第 39 轮收口定向验证](2026-10-11-3ba5c2f0-r39-closeout.md) | `d7c0584e` 之后 `8a4f4b66` 至 `3ba5c2f0` 的 20 个提交 | PASS 38，FAIL 0，UNKNOWN 17 |
| [2026-10-11 本机第 38 轮收口定向验证](2026-10-11-6ec69207-r38-closeout.md) | `fe894f63` 之后 `65bdc5d8` 至 `6ec69207` 的 16 个提交 | PASS 29，FAIL 0，UNKNOWN 7 |
| [2026-10-11 本机第 37 轮收口定向验证](2026-10-11-28d375fc-r37-closeout.md) | `f323afd0` 之后 `5b55f68d` 至 `28d375fc` 的 10 个提交 | PASS 36，FAIL 0，UNKNOWN 7 |
| [2026-10-11 本机第 36 轮收口定向验证](2026-10-11-19f8319d-r36-closeout.md) | `ed3439e9` 之后 `722203b2` 至 `18a99781` 的 14 个提交 | PASS 31，FAIL 0，UNKNOWN 4 |
| [2026-10-10 本机第 35 轮收口定向验证](2026-10-10-46e22bdb-r35-closeout.md) | `423d22f6` 之后到 `46e22bdb` 的 17 个提交 | PASS 30，FAIL 0，UNKNOWN 5 |
| [2026-10-10 本机第 34 轮收口定向验证](2026-10-10-43db2ccc-r34-closeout.md) | `2203678d` 之后到 `43db2ccc` 的 21 个提交 | PASS 41，FAIL 0，UNKNOWN 7 |
| [2026-10-10 本机第 33 轮收口定向验证](2026-10-10-0e5aed28-r33-closeout.md) | `d5b7b32d` 之后到 `0e5aed28` 的 17 个提交 | PASS 30，FAIL 0，UNKNOWN 6 |
| [2026-10-10 本机第 32 轮收口定向验证](2026-10-10-831e0341-r32-closeout.md) | `e58c1201` 之后到 `831e0341` 的 25 个提交 | PASS 29，FAIL 0，UNKNOWN 7 |
| [2026-10-10 本机第 31 轮收口定向验证](2026-10-10-ef96ac7f-r31-closeout.md) | `c33cba23` 之后到 `ef96ac7f` 的 16 个提交 | PASS 32，FAIL 3，UNKNOWN 9 |
| [2026-10-10 本机第 30 轮收口定向验证](2026-10-10-48868307-r30-closeout.md) | `48868307` | PASS 28，FAIL 1，UNKNOWN 7 |
| [2026-10-10 本机第 29 轮收口定向验证](2026-10-10-b878d4be-r29-closeout.md) | `be7d3abd` 至 `b878d4be` | PASS 21，FAIL 0，UNKNOWN 0 |
| [2026-10-10 本机 target 目录合并与冷构建门禁](2026-10-10-7ff030bd-target-migrate.md) | `7ff030bd` | PASS 13，FAIL 0，UNKNOWN 0 |
| [2026-10-10 本机第 28 轮收口定向验证](2026-10-10-e02bd4b7-r28-closeout.md) | `e02bd4b7` | PASS 22，FAIL 0，UNKNOWN 0 |
| [2026-10-10 本机第 27 轮收口定向验证](2026-10-10-72fac66c-r27-closeout.md) | `72fac66c` | PASS 21，FAIL 1，UNKNOWN 0 |
| [2026-10-10 本机第 26 轮收口定向验证](2026-10-10-947ad66a-r26-closeout.md) | `947ad66a` | PASS 18，FAIL 2，UNKNOWN 0 |
| [2026-10-10 本机第 25 轮收口定向验证](2026-10-10-f6dc3875-r25-closeout.md) | `f6dc3875`（含 `a707ba39`） | PASS 18，FAIL 1，UNKNOWN 0 |
| [2026-10-10 本机第 24 轮收口定向验证](2026-10-10-7cb79ff8-r24-closeout.md) | `7cb79ff8`（`32a2078a` 与 `7cb79ff8` 两个提交 | PASS 22，FAIL 1，UNKNOWN 0 |
| [2026-10-10 本机 b03ebd8e 第 23 轮收口定向验证](2026-10-10-b03ebd8e-r23-closeout.md) | `b03ebd8e` | PASS 19，FAIL 0，UNKNOWN 1 |
| [2026-10-10 本机 9215e3ad 第 22 轮收口定向验证](2026-10-10-9215e3ad-r22-closeout.md) | `9215e3ad` 加第 22 轮未提交改动 | PASS 25，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 590d3818 第 21 轮收口定向验证](2026-10-09-590d3818-r21-closeout.md) | `590d3818` 加第 21 轮未提交改动 | PASS 23，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 a7161b52 第 20 轮收口定向验证](2026-10-09-a7161b52-r20-closeout.md) | `a7161b52` 加第 20 轮未提交改动 | PASS 18，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 2e23ac7e 结构重构门禁与真实库轮次](2026-10-09-2e23ac7e-refactor-gate-rounds.md) | `2e23ac7e` | PASS 13，FAIL 0，UNKNOWN 0 |
| [2026-10-09 第 19 轮定向轮次 82389240](2026-10-09-82389240-round19-rounds.md) | `82389240` 加第 19 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 第 18 轮定向轮次 cadec34d](2026-10-09-cadec34d-round18-rounds.md) | `cadec34d` 加第 18 轮未提交改动 | PASS 3，FAIL 0，UNKNOWN 0 |
| [2026-10-09 第 17 轮定向轮次 9558da75](2026-10-09-9558da75-round17-rounds.md) | `9558da75` 加第 17 轮未提交改动 | PASS 4，FAIL 1，UNKNOWN 0 |
| [2026-10-09 第 16 轮定向轮次 e156d49b](2026-10-09-e156d49b-round16-rounds.md) | `e156d49b` 加第 16 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 第 15 轮定向轮次 14870a4f](2026-10-09-14870a4f-round15-rounds.md) | `14870a4f` 加第 15 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 命名 Cron、串行迁移与 cache 用例的定向轮次 83eece5a](2026-10-09-83eece5a-round13-rounds.md) | `83eece5a` 加第 13 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 真实存储用例时序改写的定向轮次 6178835d](2026-10-08-6178835d-test-timing-rounds.md) | `6178835d` 加第 12 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 task-sql 与 task-kv 定向轮次 83b2a9db](2026-10-08-83b2a9db-task-rounds.md) | `83b2a9db` 加第 11 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 task-sql 定向轮次 8beae8d0](2026-10-08-8beae8d0-task-sql-rounds.md) | `8beae8d0` 加第 8 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |

## 性能与容量

| 日期 | 代码身份 | 结果计数 |
| --- | --- | --- |
| [2026-10-12 AWS 定向复测 fac7c6e6](2026-10-12-fac7c6e6-aws-targeted.md) | `fac7c6e6` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-12 AWS 定向复测 c0474457](2026-10-12-aws-c0474457.md) | `c0474457` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-12 本机 S9、S10 锚点对照与 S16（数据无效）](2026-10-12-1c2dc484-perf-s9-s10-s16-anchor.md) | `1c2dc484` | PASS 0，FAIL 0，UNKNOWN 3 |
| [2026-10-12 本机 perf-smoke](2026-10-12-518e3ffb-perf-smoke.md) | `518e3ffb` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-11 本机 S4-plain 锚点对照与 perf-smoke](2026-10-11-6be24bc7-perf-s4-plain-and-smoke.md) | `6be24bc7` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-11 本机 S4-plain 锚点对照](2026-10-11-19f8319d-r36-perf-s4-plain-anchor.md) | `19f8319d` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-10 本机 S9 与 S10 锚点对照及 perf-smoke](2026-10-10-46e22bdb-r35-perf-s9-s10-anchor.md) | `423d22f6` 之后第 35 轮的未提交工作区 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-10 本机 CBOR 成本对照与 perf-smoke 上限校准](2026-10-10-0b0f491c-perf-cbor-calibration.md) | `0b0f491c`（测量用工作区干净的 `0c223554` 构建 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 82389240 1 vCPU 容器冒烟首次运行](2026-10-09-82389240-perf-1vcpu-container.md) | `82389240` 加第 19 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 82389240 S24 新路径校准与 S3、S25 锚点对照](2026-10-09-82389240-s24-s25-calibration.md) | `82389240` 加第 19 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 87ebe624 perf-smoke 校准](2026-10-09-87ebe624-perf-smoke-calibration.md) | `87ebe624` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-09 本机 S25 对照与第 14 轮定向轮次 6366f964](2026-10-09-6366f964-round14-s25-rounds.md) | `6366f964` 加第 14 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 本机 83b2a9db S25 校准](2026-10-08-83b2a9db-s25-calibration.md) | `83b2a9db` 加第 11 轮未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 AWS 定向复测 d12a3841](2026-10-08-aws-d12a.md) | `d12a3841` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 AWS HTTP 公共路径压缩](2026-10-08-aws-http-path.md) | `cb9cede9`、`5acc4b23` 与 `c32bea97` | PASS 8，FAIL 0，UNKNOWN 1 |
| [2026-10-08 本机 ce0ccf10 perf-smoke 校准](2026-10-08-ce0ccf10-perf-smoke-calibration.md) | `ce0ccf10` 加未提交工作区 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 AWS 定向复测 5acc4b23](2026-10-08-aws-5acc.md) | `5acc4b23` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 AWS S4 与 S16 profile](2026-10-08-aws-s4-s16-profile.md) | `cb9cede9`、`ca70bcb7` 与分支 `s4fix` 的 `a5f6c6bb` | PASS 8，FAIL 1，UNKNOWN 1 |
| [2026-10-08 AWS 定向复测](2026-10-08-aws-ca70.md) | `ca70bcb7` | PASS 2，FAIL 0，UNKNOWN 0 |
| [2026-10-07 1 vCPU 容器回退二分](2026-10-07-perf-1vcpu-bisect.md) | `cb9cede9..d4e17c46` 的 38 个 revision | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-07 AWS 多机复测](2026-10-07-aws-e386.md) | `e3868034` | PASS 2，FAIL 0，UNKNOWN 0 |
| [2026-10-07 本机 a7edde7c perf-smoke 校准](2026-10-07-a7edde7c-perf-smoke-calibration.md) | `a7edde7c` | PASS 0，FAIL 0，UNKNOWN 2 |
| [2026-10-06 本机 cc4cbfa9 S16 回退二分](2026-10-06-cc4cbfa9-local.md) | `bcbec996` 至 `4a0a9df6` 的 15 个 revision 与 `cc4cbfa9` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-06 本机 d841b260 定向性能](2026-10-06-d841b260-perf-local.md) | 收口身份 `3d7190e5`（rebase 前为 `d841b260`） | PASS 0，FAIL 0，UNKNOWN 2 |
| [2026-10-05 MySQL 持久 Task 判别试验](2026-10-05-mysql-task-probe.md) | 收口身份 `7e83b771` 与 `874a5756` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-04 本机 43b2dbe8](2026-10-04-43b2dbe8-local.md) | `43b2dbe8` | PASS 2，FAIL 6，UNKNOWN 0 |
| [2026-10-03 本机 629ed117](2026-10-03-629ed117-local.md) | `629ed117` | PASS 5，FAIL 4，UNKNOWN 0 |
| [2026-10-03 本机 S24](2026-10-03-s24-local.md) | 收口身份 `fafbe8fc`（rebase 前为 `845ef55f`） | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-02 AWS 最终验收批次](2026-10-02-aws-cb9c.md) | `cb9cede9` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 AWS 性能面](2026-09-29-surfaces-aws.md) | `bcbec996` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-30 AWS 混合负载 soak](2026-09-30-soak-aws.md) | `0a5057d6` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 browser runtime](2026-09-29-browser-local.md) | `2ea088fd` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 AWS PostgreSQL 领取计划双峰](2026-09-29-aws-b633-6d3ac394.md) | 修复前 `a83e0093` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机进程成本](2026-09-29-cost-local.md) | `f7bec0c8` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机性能面](2026-09-29-surfaces-local.md) | `2e7ba4c5` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 边界持续超限](2026-09-29-saturate.md) | `0cbfb096` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-28 AWS cde8358](2026-09-28-aws-cde8358.md) | `cde83589`（构建 HEAD `2f0d0dc0` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-28 AWS 224ea0d](2026-09-28-aws-224ea0d.md) | `224ea0d2624d27b23d5248a536c945a4a532743d` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-28 AWS 3f4f601](2026-09-28-aws-3f4f601.md) | `3f4f601e600537a29a46ba93d7d30a2008bd2692` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-27 AWS 4ce8a5a](2026-09-27-aws-4ce8a5a.md) | `4ce8a5abc3cc09f9df7be3cdecc23f9e4672854a` | PASS 1，FAIL 0，UNKNOWN 0 |
| [2026-09-27 AWS 0bcf2b0](2026-09-27-aws-0bcf2b0.md) | `1ce46acfc5f27bc4e969cc2ddefd668aafff76a4` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-27 AWS](2026-09-27-aws.md) | `ef4629c9c6e72a19eebdc052f373fe6dedae7647` | PASS 0，FAIL 0，UNKNOWN 3 |
| [2026-09-25 领取跳过被锁 root](2026-09-25-claim-contended-root.md) | `3b99e99` 加领取改动 | PASS 3，FAIL 4，UNKNOWN 0 |
| [2026-09-25 图读取快照](2026-09-25-graph-read-snapshot.md) | `099b171e` 与 `c6715fcb` | PASS 5，FAIL 3，UNKNOWN 0 |
| [2026-09-25 child 统计](2026-09-25-child-stats.md) | `f979a195` 与 `8afb9916` | PASS 2，FAIL 0，UNKNOWN 0 |
| [2026-09-24 AWS](2026-09-24-aws.md) | `f74e0e262686ad523ac2fc92542c359c87309098` | PASS 2，FAIL 0，UNKNOWN 0 |
| [2026-09-24 dispatch](2026-09-24-dispatch.md) | `2c4363f1` 与 `6187633` | PASS 2，FAIL 0，UNKNOWN 0 |
| [2026-09-24](2026-09-24.md) | `9ada92de0006b753418628f107fe5ee01f62917a` | PASS 20，FAIL 0，UNKNOWN 0 |
| [2026-09-23](2026-09-23.md) | `a9ae5cdd4916981b3d744e535d5853948727c009` | PASS 12，FAIL 0，UNKNOWN 0 |
| [2026-09-06](2026-09-06.md) | `5e90a8d` | PASS 21，FAIL 0，UNKNOWN 5 |

## 可靠性、故障注入、fuzz 与部署

| 日期 | 代码身份 | 结果计数 |
| --- | --- | --- |
| [2026-10-24 本机 feb999b996 disk-full 的 mysql-binlog 与 tidb 后端、mixed-cluster 的 Event 发射 503 与 504](2026-10-24-feb999b9-disk-full-mixed-cluster.md) | `feb999b996` | PASS 13，FAIL 0，UNKNOWN 0 |
| [2026-10-24 本机 e3a898ee db-outage 五个格子、Fly 仪表盘卡片库中断与 Linux 上的 lingering close 和 LEAK 复核](2026-10-24-e3a898ee-known-issues-runs.md) | `e3a898ee` | PASS 12，FAIL 1，UNKNOWN 0 |
| [2026-10-14 本机第 49 轮 W1-R9 Redis 拓扑上的 Cache 与 Security 限流 8e613650](2026-10-14-8e613650-r49-r9.md) | `8e613650` | PASS 11，FAIL 0，UNKNOWN 1 |
| [2026-10-14 本机第 49 轮 W1-R8 durable Event 真实库后端 b1d44132](2026-10-14-b1d44132-r49-r8.md) | `b1d44132` | PASS 17，FAIL 0，UNKNOWN 1 |
| [2026-10-14 本机第 49 轮 W1-R7 Cron 多进程故障 8bcc43d1](2026-10-14-8bcc43d1-r49-r7.md) | `8bcc43d1` | PASS 12，FAIL 0，UNKNOWN 1 |
| [2026-10-14 本机第 49 轮 W1-R6 Resident 存储中断与滚动替换 77f6920a](2026-10-14-77f6920a-r49-r6.md) | `77f6920a` | PASS 20，FAIL 0，UNKNOWN 1 |
| [2026-10-13 本机第 49 轮 W1-R5 数据源中断扩展 70dbdb63](2026-10-13-70dbdb63-r49-r5.md) | `70dbdb63` | PASS 25，FAIL 0，UNKNOWN 1 |
| [2026-10-13 本机第 49 轮 W1-R4 Fly 集群故障场景 63179339](2026-10-13-63179339-r49-r4.md) | `63179339`（框架修复 `bbf78475`） | PASS 16，FAIL 0，UNKNOWN 1 |
| [2026-10-13 本机第 49 轮 W1-R3 Search 同步 relay 故障场景 41876327](2026-10-13-41876327-r49-r3.md) | `41876327` | PASS 11，FAIL 0，UNKNOWN 1 |
| [2026-10-13 本机第 49 轮 W1-R2 Task 数据源分区 f81f68ee](2026-10-13-f81f68ee-r49-r2.md) | `f81f68ee` | PASS 16，FAIL 0，UNKNOWN 2 |
| [2026-10-13 本机第 49 轮 W1-R1 新旧版本混跑 88f4c97a](2026-10-13-88f4c97a-r49-r1.md) | `88f4c97a` | PASS 19，FAIL 0，UNKNOWN 1 |
| [2026-10-12 本机 fuzz 每个 target 10 秒](2026-10-12-8de5f302-fuzz-10s.md) | `8de5f302` | PASS 42，FAIL 0，UNKNOWN 0 |
| [2026-10-08 kind 滚动发布 305083b7](2026-10-08-305083b7-k8s-rolling.md) | `305083b7` 加未提交改动 | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-08 Linux ASan fuzz 305083b7](2026-10-08-305083b7-fuzz-asan.md) | `305083b7` 加未提交改动（补丁 sha256 见记录） | PASS 35，FAIL 0，UNKNOWN 0 |
| [2026-10-08 Linux reliability d12a3841](2026-10-08-d12a3841-linux-reliability.md) | `d12a3841` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-07 Linux reliability](2026-10-07-3ec6ce33-linux-reliability.md) | `3ec6ce33` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-06 本机 29290e3b 真实服务轮次与故障注入](2026-10-06-29290e3b-local.md) | `79f30677` 与只改测试的 `29290e3b` | PASS 5，FAIL 0，UNKNOWN 0 |
| [2026-10-05 本机 6050e0b5 定向](2026-10-05-6050e0b5-local.md) | `6050e0b5` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-04 B645 持久 Task 过期与 Redis 回复错位](2026-10-04-b645-task-storage.md) | `eec81694`（db-outage 循环）、`1c9013de`、`4dc9d542`、`ccfe14c6` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-10-04 本机 OrbStack Linux 65070a3a](2026-10-04-65070a3a-linux.md) | `65070a3a` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-30 AWS docker 放置 Resident R0-R10](2026-09-30-partition-aws.md) | `d2b20bf0` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 C6 全能力混合负载](2026-09-29-mixed-cluster-local.md) | `6b873ecf` 加同一 commit 的 `mixed_cluster` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 C5 慢盘](2026-09-29-slow-disk-local.md) | `f202cdd0` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 C4 数据源断连与恢复](2026-09-29-db-outage-local.md) | `04d89cc9` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 C3 Fly 多租户后台](2026-09-29-fly-tenant-local.md) | `2b6b5984` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 C2 游戏房间](2026-09-29-rooms-local.md) | `f9cdc52c` | PASS 0，FAIL 0，UNKNOWN 0 |
| [2026-09-29 本机 C1 账号长连接](2026-09-29-account-local.md) | `26229f7b` | PASS 0，FAIL 0，UNKNOWN 0 |

## 旧身份对照

较早的记录写的是「基线加未提交改动」，对应的改动落在基线之后、提交说明与记录所列改动一致的那个提交，例如 `9215e3ad` 加第 22 轮未提交改动即 `aaa6f465`。

部分记录按运行时的分支提交命名，这些提交 rebase 后在 main 上的对应提交（subject 相同）：`d841b260` -> `3d7190e5`、`c913f744` -> `88ed7a11`、`090c4331` -> `d48d3375`、`a5f6c6bb` -> `5ee01122`、`08975b60` -> `09770c19`、`845ef55f` -> `fafbe8fc`。
