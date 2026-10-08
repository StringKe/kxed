# 验收记录

本目录保存与具体 revision、环境和命令绑定的验证结果。结果不随后续提交自动更新，也不替代 [验收规范](../BENCH.md) 或 [本地门禁](../../CONTRIBUTING.md#本地门禁)。

[benchmark README](../../benchmark/README.md) 说明测试配置与运行方法，不保存结果。性能数据在下表各记录中，包含硬件与数据库配置、实例数、完成数量、QPS、Task 吞吐、延迟和内存口径。

部分记录按运行时的分支提交命名，这些提交 rebase 后在 main 上的对应提交（subject 相同）：`d841b260` -> `3d7190e5`、`c913f744` -> `88ed7a11`、`090c4331` -> `d48d3375`、`a5f6c6bb` -> `5ee01122`、`08975b60` -> `09770c19`、`845ef55f` -> `fafbe8fc`。

| 日期 | 代码身份 | 覆盖范围 |
| --- | --- | --- |
| [2026-10-08 task-sql 定向轮次 8beae8d0](2026-10-08-8beae8d0-task-sql-rounds.md) | `8beae8d0` 加第 8 轮未提交改动 | `cargo xtask services rounds --sql pg\|mysql --only task-sql`，覆盖 `81d086a5` 的 Cron 持久模板解析与认领：PostgreSQL 320 个、MySQL 314 个用例全部 PASS |
| [2026-10-08 kind 滚动发布 305083b7](2026-10-08-305083b7-k8s-rolling.md) | `305083b7` 加未提交改动 | `cargo xtask k8s-rolling`：单节点 kind 上 `deploy/k8s/app` 滚动发布 PASS，2239 次请求全部 200，74 个持久 Task 全部成功，旧 Pod 退出码 0；Ingress 与 Gateway API 未运行 |
| [2026-10-08 Linux ASan fuzz 305083b7](2026-10-08-305083b7-fuzz-asan.md) | `305083b7` 加未提交改动（补丁 sha256 见记录） | OrbStack Linux 容器 `cargo xtask fuzz run --seconds 60`，以 `-s address` 构建：35 个 target 全部 PASS，种子与回归回放通过；长时间 fuzz 未运行 |
| [2026-10-08 Linux reliability d12a3841](2026-10-08-d12a3841-linux-reliability.md) | `d12a3841` | OrbStack Linux 特权容器 `cargo xtask reliability` 8 步全部 PASS，含 Resident R0-R11（R10/R11 docker 放置分区）、db-outage、slow-disk 与 C6 混合负载，覆盖 `1b2a8ae1` 之后的 Resident 改动 |
| [2026-10-08 AWS 定向复测 d12a3841](2026-10-08-aws-d12a.md) | `d12a3841`，另列 binary 摘要 | AWS 10 台 ssh 放置下复测不需要外部数据库的 16 个性能面、单实例 B/F、HTTP 对照与 dispatch，测量前清页缓存；S16 FAIL，其余 PASS，各项判定见 [BENCH 第 1.1 节](../BENCH.md#11-证据边界) |
| [2026-10-08 本机 d12a3841 verify-all](2026-10-08-d12a3841-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `d12a3841` | verify-all 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 118，FAIL 0，UNKNOWN 1，SKIP 1；未通过：bench kxed-surfaces N=1 floors |
| [2026-10-08 AWS HTTP 公共路径压缩](2026-10-08-aws-http-path.md) | `cb9cede9`、`5acc4b23` 与 `c32bea97`，另列 binary 摘要 | c7gd.medium 本机放置同机交替五轮与 PMU 计数：公共路径增量来自多出的时钟读取、`DefaultBodyLimit` 路由层与 `CancellationToken` 加锁，修复后 S3 为 `cb9cede9` 的 0.984 倍，HTTP 对照 0.961 与 0.965 倍，S4 kxed 中位数 32,479/s（`5acc4b23` 的 1.108 倍）；ssh 放置下限 UNKNOWN；新写入的 binary 未经页缓存预读时 iTLB 缺失偏高 |
| [2026-10-08 本机 ce0ccf10 perf-smoke 校准](2026-10-08-ce0ccf10-perf-smoke-calibration.md) | `ce0ccf10` 加未提交工作区 | 连续 3 次 `cargo xtask perf-smoke`，按中位数乘 1.5 重定 S4-plain、S13、S5、S7 上限；第 1 次 S10 过载恢复 FAIL，第 2、3 次 PASS |
| [2026-10-08 AWS 定向复测 5acc4b23](2026-10-08-aws-5acc.md) | `5acc4b23`，另列 binary 摘要 | AWS 10 台 ssh 放置下复测 S3/S4/S5/S13/S16、单实例 B/F、HTTP 对照与 dispatch，与 `ca70bcb7`、`e3868034`、`cb9cede9` 对比：S4 N=1 升到 29,249/s（`ca70bcb7` 的 1.300 倍），S16 为 18,939/s，均仍低于下限，FAIL；S5 升到 88,676/s，S13、S3、单实例、HTTP 对照与 dispatch PASS |
| [2026-10-08 本机 5acc4b23 verify-all](2026-10-08-5acc4b23-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `5acc4b23` | verify-all 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 115，FAIL 2，UNKNOWN 1，SKIP 1；未通过：release perf-smoke、bench kxed-surfaces N=1 floors、rounds task-sql-clock mysql |
| [2026-10-08 AWS S4 与 S16 profile](2026-10-08-aws-s4-s16-profile.md) | `cb9cede9`、`ca70bcb7` 与分支 `s4fix` 的 `a5f6c6bb`，另列 binary 摘要 | c7gd.medium 本机放置同机交替与 PMU 计数：S4 下降来自多出的指令与 Graviton3 上的 L1i、L2 缺失，`with_state` 与手写中间件修复后为 `cb9cede9` 的 0.90 至 0.99 倍，ssh 放置下限 UNKNOWN；S16 从 17,604/s 升到 19,284/s，低于 21,000/s 仍 FAIL |
| [2026-10-08 AWS 定向复测](2026-10-08-aws-ca70.md) | `ca70bcb7`，另列 binary 摘要 | AWS 10 台 ssh 放置下复测单实例 B/F、HTTP 对照、dispatch、S3/S4/S5/S13/S16、O1-O6 与 L26，与 `e3868034`、`cb9cede9` 对比：S13 回到下限之上（323,996/s），HTTP kxed/Axum 回升到 70.4% 与 68.8%，O1-O6 与 L26 PASS；S4（22,502/s）与 S16（17,699/s）仍低于 N=1 下限，FAIL |
| [2026-10-08 本机 ca70bcb7 verify-all](2026-10-08-ca70bcb7-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `ca70bcb7` | verify-all 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 117，FAIL 0，UNKNOWN 1，SKIP 1；未通过：bench kxed-surfaces N=1 floors |
| [2026-10-07 1 vCPU 容器回退二分](2026-10-07-perf-1vcpu-bisect.md) | `cb9cede9..d4e17c46` 的 38 个 revision，修复为 `b37455b4`、`72442e05`、`1b2a8ae1`、`eca4d8a2`，另列 binary 摘要 | OrbStack 容器限 1 个 CPU 二分单实例 HTTP、S4、S13 与 dispatch：S13 回退来自 `b797d009`，修复后为 `cb9cede9` 的 1.05 倍；HTTP 三级台阶中 `b32fb342` 一级已收回，kxed/Axum 0.687 升到 0.733；S4 容器内 0.88 升到 0.91 倍；AWS 复测与 S4 的 AWS 幅度为 UNKNOWN |
| [2026-10-07 Linux reliability](2026-10-07-3ec6ce33-linux-reliability.md) | `3ec6ce33`，`mixed-cluster` 为 `77d0ebe4` | OrbStack Linux 特权容器 `cargo xtask reliability` 8 步全部 PASS，含 Resident R10/R11 docker 放置分区、db-outage、slow-disk 与 C6 混合负载 |
| [2026-10-07 AWS 多机复测](2026-10-07-aws-e386.md) | `e3868034`，另列 binary 摘要 | AWS 10 台 ssh 放置下第 3.1 至 3.7 节批次、dispatch 本机拆分、Resident R0-R11 连续 3 次（含 ssh 放置的 R10 与 R11 多机分区）、S20 以外的性能面与有界资源超限，与 `cb9cede9` 对比；S4、S13、S16 下限、S12、L26 为 FAIL，`kxed-orchestrator` 被画像预检拒绝，O1-O6 为 UNKNOWN |
| [2026-10-07 本机 e3868034 verify-all](2026-10-07-e3868034-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `e3868034` | verify-all 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 115，FAIL 2，UNKNOWN 1，SKIP 1；未通过：bench kxed-surfaces N=1 floors、bench kxed-saturate run 2、bench kxed-saturate run 3 |
| [2026-10-07 本机 de6dbb69 verify-all](2026-10-07-de6dbb69-verify-all-gate-release-bench-deploy-services-up-rounds-fuzz.md) | `de6dbb69` | verify-all 局部运行（只含 gate、release、bench、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 112，FAIL 3，UNKNOWN 0，SKIP 1；未通过：bench kxed-saturate run 2、bench kxed-saturate run 3、rounds seaorm tidb |
| [2026-10-07 本机 a7edde7c perf-smoke 校准](2026-10-07-a7edde7c-perf-smoke-calibration.md) | `a7edde7c`，对照 `ba54b834` 与 `20c8bb35`、`1d758050` 的引入值 | perf-smoke 各比值上限的原始值，F1d 比值上限首次校准（80.3），`267268a6` 多数通过与 S16 复跑口径所依据的 F2 与 S16 样本；已知回退 binary 在新规则下仍判 FAIL 的反例 UNKNOWN |
| [2026-10-07 本机 a7edde7c verify-all](2026-10-07-a7edde7c-verify-all-release.md) | `a7edde7c` | verify-all 局部运行（只含 release，其余阶段 SKIP，不是完整 verify-all）：PASS 6，FAIL 0，UNKNOWN 0，SKIP 6 |
| [2026-10-07 本机 a7edde7c verify-all](2026-10-07-a7edde7c-verify-all-deploy.md) | `a7edde7c` | verify-all 局部运行（只含 deploy，其余阶段 SKIP，不是完整 verify-all）：PASS 8，FAIL 0，UNKNOWN 0，SKIP 6 |
| [2026-10-07 本机 ba54b834 verify-all](2026-10-07-ba54b834-verify-all-gate-release-deploy-services-up-rounds-fuzz.md) | `ba54b834` | verify-all 局部运行（只含 gate、release、deploy、services-up、rounds、fuzz，其余阶段 SKIP，不是完整 verify-all）：PASS 98，FAIL 2，UNKNOWN 7，SKIP 1；未通过：release perf-smoke、deploy image、deploy compose-n1、deploy compose-nginx、deploy compose-caddy、deploy compose-split、deploy compose-full-stack、deploy container、deploy ec2-proxy |
| [2026-10-06 本机 cc4cbfa9 S16 回退二分](2026-10-06-cc4cbfa9-local.md) | `bcbec996` 至 `4a0a9df6` 的 15 个 revision 与 `cc4cbfa9` | S16 N=1 每操作指令数从 294k 升到 351k，`cc4cbfa9` 降到 323k；高负载下吞吐比值为 UNKNOWN；macOS `sample` 对照锁让出与 memmove |
| [2026-10-06 本机 29290e3b 真实服务轮次与故障注入](2026-10-06-29290e3b-local.md) | `79f30677` 与只改测试的 `29290e3b`，另列 binary 摘要 | verify-all rounds 阶段的 3 个 FAIL 的原因与复跑（墙钟用例缺陷已修复，`task-sql pg` 高负载超时），perf-smoke、gates、N=10 orchestrator、MySQL 持久 Task N=1、4、10 首次 PASS，docker 放置 Resident R0-R11 PASS；db-outage 35 格 PASS，TiDB N=1 Redis stop 一次读到 404，复跑 PASS，根因 UNKNOWN |
| [2026-10-06 本机 79f30677 verify-all](2026-10-06-79f30677-verify-all.md) | `79f30677` | verify-all 只运行 rounds 阶段（pg、mysql、tidb、redis、valkey 与 rustfs）：PASS 33，FAIL 3，SKIP 5；未通过：rounds task-sql pg、rounds task-sql-clock pg、rounds task-sql-clock mysql，复跑见 29290e3b 记录 |
| [2026-10-06 本机 d841b260 定向性能](2026-10-06-d841b260-perf-local.md) | `d841b260` 与 `cde83589`、`629ed117` 对照 binary | PostgreSQL 持久 Task 回退归因（回池探测与 ping），MySQL group commit 的每 Task 提交与 fsync，`blackhole_release` 在原版 sqlx-core 上 MySQL 2/2 FAIL，Noise 加密下的通道对照与 16KiB Event，本机 dispatch 成本拆分与 S15；PostgreSQL 与 MySQL 的 N=4、N=10 为 UNKNOWN |
| [2026-10-05 本机 6050e0b5 定向](2026-10-05-6050e0b5-local.md) | `6050e0b5`，另列 binary 摘要 | 本机 gates、N=10 orchestrator、MySQL 持久 Task、S12、S12b、S24、L13、L37，OrbStack docker 放置 Resident R0-R11 一次，db-outage 五种后端含黑洞 36 格；MySQL 持久 Task 两次 FAIL，与 `43b2dbe8` 同族，其余 PASS |
| [2026-10-05 MySQL 持久 Task 判别试验](2026-10-05-mysql-task-probe.md) | `fix/S2` 分支 `ce6e9835` 与 `3328651a` 的 release binary | 专用 MySQL 容器上 N=4 的提交 fsync 开关对照、10ms 与 100ms 轮询对照与行锁等待采样：admission 延迟与 FAIL 以提交 fsync 为主因，轮询间隔已排除；候选加锁锁住已被别的进程领走的行是次要串行点，加锁前重读后行锁等待减半；默认 fsync 下的扩容倍率 UNKNOWN |
| [2026-10-04 本机 43b2dbe8](2026-10-04-43b2dbe8-local.md) | `43b2dbe8`，另列 binary 摘要 | Noise 加密 Fabric 下本机第 3.1 至 3.7 节 release 门禁、OrbStack docker 放置 Resident R0-R11 连续 3 次、性能面、S20、S22、有界资源超限，并与 `629ed117` 的明文 Fabric 对比；gates、orchestrator、Resident、Event、PostgreSQL/Redis/Valkey Task 与 browser PASS；MySQL Task 5 次 FAIL（`629ed117` 对照 2 次也 FAIL）、S12、S12b、L37 FAIL，L13、L17、L49-search、S24 间歇 FAIL；S21 UNKNOWN |
| [2026-10-04 B645 持久 Task 过期与 Redis 回复错位](2026-10-04-b645-task-storage.md) | `eec81694`（db-outage 循环）、`1c9013de`、`4dc9d542`、`ccfe14c6` | P1 至 P4 四个候选机制都已证实能产生 404，都已排除为 B645 的原因，并且都有防护与检测；libfaketime 墙钟前跳在新旧逻辑上对照；fred 形似 pubsub 帧的回复错位已复现并打补丁；db-outage valkey 20 轮、redis 5 轮（含黑洞）全部 PASS，`reply_mismatch`、`read_not_found` 与时钟跳变计数均为 0 |
| [2026-10-04 本机 OrbStack Linux 65070a3a](2026-10-04-65070a3a-linux.md) | `65070a3a`，另列 binary 摘要 | OrbStack VM 内 root 特权容器（aarch64，glibc 2.41）上 C5 慢盘、L14 在 `MALLOC_ARENA_MAX=2` 下 60s 3 次与 180s 对照、S20 的 Linux RSS 3 次、`cargo xtask reliability` 8 步与 Resident 补跑 3 次，全部 PASS；tmpfs 不支持 fsfreeze；`dbdda32b` 上 db-outage 直连容器地址 36 格 PASS，黑洞下 Fred 连接在首次重传后约 5.2s 以 `ETIMEDOUT` 中止，`TCP_USER_TIMEOUT` 5000ms 生效 |
| [2026-10-03 本机 629ed117](2026-10-03-629ed117-local.md) | `629ed117`，另列 binary 摘要 | 本机第 3.1 至 3.7 节 release 门禁、OrbStack docker 放置 Resident R0-R11 连续 3 次、性能面、S20、S22、有界资源超限，C2、C3、C4（含黑洞）、C5b、C6 故障注入；L12-ws、L13、L19、L24、S17 两次 FAIL，L14、S23 间歇 FAIL；末节为修复后在 `75e422a2` 上的复跑，七项各 2 次 PASS |
| [2026-10-03 本机 S24](2026-10-03-s24-local.md) | 基线 3 次为 `845ef55f` 填入上限前的工作树，确认运行为 `845ef55f`，另列 binary 摘要 | 本机 S24 Fly Resource 表格排序、翻页、筛选的服务端每事件耗时与回执字节，第 3.9 节 S24 上限的基线；第 2 次过载恢复 FAIL |
| [2026-10-02 AWS 最终验收批次](2026-10-02-aws-cb9c.md) | `cb9cede9`，另列 binary 摘要；C7b 另加只改启动器的补丁 | AWS 10 台 ssh 放置下第 3.1 至 3.7 节完整批次、性能面、有界资源超限、S20、S21 soak、PostgreSQL MapReduce 连续 20 次、MySQL MapReduce 扩容复测与多机网络分区；R9、S16、S23、L14、L24、S20 为 FAIL |
| [2026-09-29 AWS 性能面](2026-09-29-surfaces-aws.md) | `bcbec996`，另列 binary 摘要 | AWS 10 台 ssh 放置下 S4-S9、S13、S16-S19 的吞吐、N=10 倍率、分位延迟、外部对照与 2 倍过载，第 3.9 节门槛的基线 |
| [2026-09-30 AWS docker 放置 Resident R0-R10](2026-09-30-partition-aws.md) | `d2b20bf0`，另列 binary 摘要 | AWS 控制机 3 个容器上 R0-R10 连续 3 次 PASS，含 R10 五种 Fabric 网络分区、SIGSTOP 与 SIGKILL 接管 |
| [2026-09-30 AWS 混合负载 soak](2026-09-30-soak-aws.md) | `0a5057d6`，另列 binary 摘要 | AWS 10 台 ssh 放置下 110 个 worker 混合负载 2 小时，RSS、描述符、线程与 p99 无漂移，停服后回到建服前，第 3.9 节 S21 判据的基线 |
| [2026-09-29 本机 C6 全能力混合负载](2026-09-29-mixed-cluster-local.md) | `6b873ecf` 加同一 commit 的 `mixed_cluster` | N=1 与 N=3 真实 full-backend 进程在 Task、Event、push、房间与 Cron 混合负载下逐一 SIGSTOP 与 SIGKILL，10/10 PASS |
| [2026-09-29 本机 C5 慢盘](2026-09-29-slow-disk-local.md) | `f202cdd0`，另列 binary 摘要 | fsfreeze 周期冻结下 Task 提交与领取的有界失败与恢复，N=3 同盘与 SIGSTOP、SIGKILL，Q13 错误类别复现 |
| [2026-09-29 本机 C4 数据源断连与恢复](2026-09-29-db-outage-local.md) | `04d89cc9`，修复后 `1472e8c3` | 四种数据源停机与冻结下的有界失败、readiness 翻转、无重启恢复；`04d89cc9` 上 9/10，MySQL 冻结后读旧快照的问题修复后 mysql 与 valkey 格子 20/20，Valkey 1 次未定位失败 |
| [2026-09-29 本机 C3 Fly 多租户后台](2026-09-29-fly-tenant-local.md) | `2b6b5984` | N=1 与 N=3 真实进程下 Fly 登录、TOTP、行级授权、租户隔离、限流，SIGSTOP 与 SIGKILL 后的重挂与幂等 |
| [2026-09-29 本机 C2 游戏房间](2026-09-29-rooms-local.md) | `f9cdc52c` | N=1 与 N=3 真实 full-backend 进程下房间冻结、crash 后每分只落账一次，亲和结算的判据说明 |
| [2026-09-29 本机 C1 账号长连接](2026-09-29-account-local.md) | `26229f7b`，另列 binary 摘要 | N=1 与 N=3 真实进程下账号长连接在冻结、恢复与 crash 后的交接，修复前后对照与接管时刻 |
| [2026-09-29 本机 browser runtime](2026-09-29-browser-local.md) | `2ea088fd`，另列 binary 摘要 | headless Chrome 中 S22 的首连、runtime.js 体积与压缩体积、点击到 DOM 延迟、morph 耗时与 WebSocket echo 对照，帧对齐等待的拆分 |
| [2026-09-29 AWS PostgreSQL 领取计划双峰](2026-09-29-aws-b633-6d3ac394.md) | 修复前 `a83e0093`，修复后 `6d3ac394`，另列 binary 摘要 | 同一 PostgreSQL 实例上各连续 20 次完整 Task 矩阵：主键改为 `(id, namespace)` 后 MapReduce N=8 与 N=10 不再出现低档，修复前 N=8 有 11 次低于 400 child/s |
| [2026-09-29 本机进程成本](2026-09-29-cost-local.md) | `f7bec0c8`，第 3.9 节 S20 门槛基线取同一记录中 `77b504c7` 的 3 次复测，另列 binary 摘要 | 本机 S20 启动就绪、空闲内存与 CPU、每连接内存、10 进程同时启动与 axum 对照，启动 200ms 的 quanta 校准定位，`kxed-example-hello` 冷编译与大小 |
| [2026-09-29 本机性能面](2026-09-29-surfaces-local.md) | `2e7ba4c5`，另列 binary 摘要 | 本机 `kxed-surfaces` 10 个面的 N=1/10 吞吐、分位延迟、外部对照与 2 倍过载，S17 N=10 在 moka 写日志通道上的超时排查 |
| [2026-09-29 边界持续超限](2026-09-29-saturate.md) | `0cbfb096`，另列 binary 摘要 | 本机 `kxed-saturate` 35 个驱动各 60s 持续超限，L5 与 L15 的 60s 内存误判及 180s 复测 |
| [2026-09-28 AWS cde8358](2026-09-28-aws-cde8358.md) | `cde83589`（构建 HEAD `2f0d0dc0`，差异只有 `.md`），另列 binary 摘要 | AWS 10 台完整 release 矩阵全部 PASS 与 `224ea0d2` 对比、完整本地门禁与依赖 advisory |
| [2026-09-28 AWS 224ea0d](2026-09-28-aws-224ea0d.md) | `224ea0d2624d27b23d5248a536c945a4a532743d`，另列 binary 摘要 | AWS 10 台完整 release 矩阵与 `3f4f601e` 对比、单实例首轮 FAIL 与排查实验、同一 revision 的完整本地门禁 |
| [2026-09-28 AWS 3f4f601](2026-09-28-aws-3f4f601.md) | `3f4f601e600537a29a46ba93d7d30a2008bd2692`，另列 binary 摘要 | AWS 10 台 1 vCPU 测试机的完整 release 矩阵与 `4ce8a5ab` 逐项对比、同一 revision 的完整本地门禁与依赖 advisory |
| [2026-09-27 AWS 4ce8a5a](2026-09-27-aws-4ce8a5a.md) | `4ce8a5abc3cc09f9df7be3cdecc23f9e4672854a`，另列 binary 摘要 | AWS 10 台 1 vCPU 测试机的完整 release 矩阵与 `0bcf2b0d` 逐项对比、MySQL 领取分段聚合后 3 次矩阵、SQLite F3 恢复、Resident、dispatch 与 HTTP 复测 |
| [2026-09-27 AWS 0bcf2b0](2026-09-27-aws-0bcf2b0.md) | `1ce46acfc5f27bc4e969cc2ddefd668aafff76a4`，binary 在 `0bcf2b0d` 构建且逐字节一致，另列 binary 摘要 | AWS 10 台 1 vCPU 测试机的完整 release 矩阵与 `ef4629c9` 逐项对比、MySQL 领取错误复现与 `1d3c0249` 归因、PostgreSQL 20 次矩阵、Resident R7 复测、`272b04a` 同机 A/B 与二分、dispatch、HTTP 与 Presence drain 复测 |
| [2026-09-27 AWS](2026-09-27-aws.md) | `ef4629c9c6e72a19eebdc052f373fe6dedae7647`，另列 binary 摘要 | AWS 10 台 1 vCPU 测试机的完整 release 矩阵与 2026-09-24 逐项对比、Resident R7 失败根因、SQL 领取修复后的恢复幅度、`272b04a` 同机 A/B、dispatch 与 Event 退化定位 |
| [2026-09-25 领取跳过被锁 root](2026-09-25-claim-contended-root.md) | `3b99e99` 加领取改动，基线同图读取快照对照，另列 binary 摘要 | AWS PostgreSQL 18 上领取在 root 被锁时同页继续取行并整图排除前后的领取超时次数与 MapReduce 吞吐 |
| [2026-09-25 图读取快照](2026-09-25-graph-read-snapshot.md) | `099b171e` 与 `c6715fcb`，另列 binary 摘要 | AWS PostgreSQL 18 上图进度与结果页改为快照读前后的 root 锁次数与耗时、MapReduce 吞吐、领取超时次数与过期统计下的查询计划 |
| [2026-09-25 child 统计](2026-09-25-child-stats.md) | `f979a195` 与 `8afb9916`，另列 binary 摘要 | 本机 MySQL 上 SQL 领取 child 统计改为主键聚合前后的 Task 与 MapReduce 吞吐、语句数与读取行数 |
| [2026-09-24 AWS](2026-09-24-aws.md) | `f74e0e262686ad523ac2fc92542c359c87309098`，另列 binary 摘要 | AWS 10 台 1 vCPU 测试机的单实例基线、容量与 HTTP 扩容、通道与网络对照、Fabric 与 Resident 故障恢复、Event、dispatch、四种共享数据源的 Task 与 MapReduce |
| [2026-09-24 dispatch](2026-09-24-dispatch.md) | `2c4363f1` 与 `6187633` | 单进程与双进程四线程计算、dispatch 分担、有界 Ask 执行、轻量调用退化、取消与回收 |
| [2026-09-24](2026-09-24.md) | `9ada92de0006b753418628f107fe5ee01f62917a`，另列工作树与 binary 摘要 | 核心通道对照、Fabric 合批、Task 存储提示与 SQL 查询、四种共享数据源、Event 传播与纯计算、Resident 故障恢复 |
| [2026-09-23](2026-09-23.md) | `a9ae5cdd4916981b3d744e535d5853948727c009`，另列工作树与 binary 摘要 | 持久 Task、Cron、MapReduce，三种 SQL 后端，框架与部署门禁，release 与多进程性能 |
| [2026-09-06](2026-09-06.md) | `5e90a8d` | 框架门禁、release 性能、Fabric 与 Resident 多进程行为 |

记录包含代码身份、环境、命令、时间、退出码、关键指标和判定。仓库不保存原始日志、逐条输出副本或日志摘要文件，也不以本机临时路径替代结果说明。

`PASS` 与 `FAIL` 只适用于该记录声明的运行。`SKIP` 表示检查不适用，`UNKNOWN` 表示缺少证据。存在间歇失败时保留全部相关样本和未解决原因，不能用一次通过覆盖失败。

记录描述实验条件、结果及限制，不记录开发任务清单、逐次编辑过程或计划。历史命令和名称保持执行时原文，当前用法由对应指南维护。
