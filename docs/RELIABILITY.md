# 故障与恢复场景

本文列出在真实业务进程上执行的故障注入测试、注入步骤与通过判据，涵盖进程强杀（SIGKILL）、进程冻结（SIGSTOP）、网络隔离分区、数据库断连、磁盘卡死（慢盘）与磁盘写满等极端异常。

框架内部通信与选主底座的单元门禁（Fabric O 系列、Resident R 系列）另见 [性能与容量验收](../benchmark/docs/BENCH.md)。

## 场景索引

| 故障场景 | 注入动作与核心验收目标 | 复现命令 |
|---|---|---|
| 带流量优雅停机（SIGTERM） | 单节点在持续处理 HTTP、WebSocket、持久任务与长轮询期间收到 SIGTERM：30s 内以 0 退出，在途请求与持久任务零丢失 | `cargo xtask shutdown-load` |
| 本机 3 节点滚动重启 | 3 副本（多数派 quorum=2）逐台摘流、发 SIGTERM 并原端口拉起新进程：全程 HTTP 仅见 200（最大停顿 <= 2s），任务全部成功，旧 WS 断连后推送收敛为 404 `no_route` | `cargo xtask shutdown-load` |
| 新旧版本进程混跑 | 上一版与当前 HEAD 镜像共用 SQLite 组网：协议版本一致时逐台平滑滚动；`HELLO_VERSION` 变更时自动拒连并走整批替换，见[停机、滚动发布与新旧版本混跑](#停机滚动发布与新旧版本混跑) | `cargo xtask upgrade-mix run --base <rev>` |
| Kubernetes 真实滚动发布 | 单节点 kind 部署 3 副本 + PostgreSQL/Redis，压测流量下执行 `rollout restart`：请求与任务提交全 200，旧 Pod 遵守 `drain_delay` 零报错退出 | `cargo xtask k8s-rolling` |
| 账号外部长连接接管 | Resident 维护的外部长连接遭遇冻结、SIGKILL 与节点接管后，旧实例立即停发心跳并在时限内关掉旧连接，见 [C1](#c1-账号长连接) | `kxed-resident-orchestrator account` |
| 游戏房间计分防重算 | `N=1` 与 `N=3` 集群下反复对繁忙节点发 SIGSTOP 与 SIGKILL，验证房间计分恰好落账一次、无重复入账，见 [C2](#c2-游戏房间) | `cargo xtask rooms-cluster` |
| Fly 多租户后台故障与分区 | `N=1` 与 `N=3` 下验证登录防重放、租户隔离、进程崩溃后浏览器带表单快照无缝重挂、跨节点 WS 代理与网络分区保护，见 [C3](#c3-fly-多租户后台) | `cargo xtask fly-cluster [host\|partition\|notify-relay]` |
| 数据库与 Redis 断连自愈 | 5 种存储后端经历容器强停、暂停与防火墙丢包黑洞：故障期有界返回 503/504 且 `/readyz` 自动摘流，恢复后免重启重连且同幂等键重提不重复建任务，见 [C4](#c4-数据源断连与恢复) | `cargo xtask db-outage` |
| 磁盘 I/O 卡死（慢盘） | 对底层 ext4 数据盘周期性执行 `fsfreeze` 冻结读写：3s 内有界返回 503/504，集群不误踢存活节点，解冻后自动恢复且超时请求绝不后台静默落盘，见 [C5](#c5-慢盘) | `cargo xtask slow-disk [sqlite\|pg\|mysql\|tidb\|redis\|valkey]` |
| 磁盘空间写满（`ENOSPC`） | 将数据卷彻底塞满触发 `ENOSPC`：进程不崩溃并在时限内返回 503/504，清理磁盘空间后免重启恢复正常写入，见 [C5b](#c5b-磁盘写满) | `cargo xtask disk-full [sqlite\|pg\|mysql\|mysql-binlog\|tidb\|redis\|valkey]` |
| 全能力混合并发故障 | 外部强占 SQLite 写锁叠加逐节点 SIGSTOP / SIGKILL：持久任务、事件广播、Cron、WS 空闲剔除、TCP/UDP 与房间账本全部自洽零丢失，见 [C6](#c6-全能力混合负载) | `cargo xtask mixed-cluster` |
| 任务执行节点与数据库断网 | 某节点与数据库断网但与集群其他节点仍连通：新节点接管前旧协程必已取消，靠存储租约挡住断网节点的迟到结算，见 [T-DS](#t-ds-task-数据源分区) | `kxed-task-orchestrator --datasource-partition` |
| `#[dispatch]` 执行节点崩溃 | 正在执行远程函数的节点遭遇 SIGKILL 或 SIGSTOP：调用方在超时内准确拿到 `Indeterminate` 未知状态错误，后续请求自动切向健康节点，见 [D-F](#d-f-dispatch-执行进程故障) | `kxed-dispatch-orchestrator --faults` |

## C1 账号长连接

- **注入方式**：运行 `kxed-resident-orchestrator account`。每个 `Account` Resident 激活时连接模拟账号网关发送带 `fence` 与 `pid` 的 `HELLO`，随后每 20ms 发送心跳并监听 `lost()` 归属失效信号（见 [RESIDENT 第 3.3 节](../capabilities/resident/docs/RESIDENT.md#33-归属失效信号)）。测试依次覆盖 `N=1`（冻结 2s 恢复、SIGKILL 重启）与 `N=3`（主节点 SIGSTOP 接管、SIGCONT 解冻、SIGKILL 接管与 SIGTERM 退出）。
- **通过判据**：
  1. 新任实例的 `fence` 编号严格大于前任实例。
  2. 新任发出 `HELLO` 后，前任绝不再发出任何一帧心跳。
  3. 被冻结的旧主节点解冻后 1s 内主动关闭旧连接，遭遇 SIGKILL 后网关侧 2s 内收回旧连接。
  4. 测试结束全部进程退出后无任何残留连接。

## C2 游戏房间

- **注入方式**：运行 `cargo xtask rooms-cluster` 启动共用 SQLite 任务库的 `full-backend` 集群。`N=3` 冷启动激活 12 个 `GameRoom` 实体后，轮番对负载最高的节点注入 SIGSTOP（Linux 下自动避开正持有 SQLite 文件写锁的瞬间）与 SIGKILL，持续投递计分消息直至封盘结算。
- **通过判据**：
  - **账本零重复、零漏记**：同一 `fence` 内落账分数严格等于前值加本轮成功计分（遇到 504 `resident_timeout` 等 `may_have_executed()` 结果未知调用时，允许落在 `[期望值, 期望值 + 未知额]` 区间内）；切换新 `fence` 后，前任迟到回执一律拦截不入账。
  - **就绪即稳态**：所有节点 `/readyz` 返回 200 时，`kxed_placement_takeover_settled` 已置为 `1`，首笔请求无需重试直接返回 200，且每个房间仅在唯一节点上激活。
  - **亲和路由与故障迁移**：任意节点领到的结算 Task 均通过亲和路由精准转发回房间所在节点执行（稳态下 `kxed_task_remote_execute_total` 零异常），SIGSTOP 与 SIGKILL 均成功触发房间自动迁移。

## C3 Fly 多租户后台

对 `examples/fly-tenant` 多租户管理后台分三个子场景验证：

### 本机多进程故障（`fly-cluster host`）

所有节点共享同一个 SQLite 业务库，在 `N=1` 与 `N=3` 下依次注入跨节点访问、SIGSTOP 期间重复点保存、WebSocket 代理下的主节点 SIGTERM 停机迁移、SIGKILL 崩溃重挂及异地节点登出：

- **登录防爆破与租户隔离**：CSRF 表单登录、TOTP 两步验证（防重放，二次提交回 401）与切换租户正常跳转 303；连续输错 5 次密码回 401，第 6 次起即使输对密码也回 429；跨租户查看列表、详情、修改均被拦截。
- **节点下线后页面无感重挂**：页面持有节点遭遇 SIGTERM（20s 内退出）或 SIGKILL 后，原登录会话保持有效，浏览器通过代理 WebSocket 收到 `remount` 信号，自动携带未提交表单快照迁移到存活节点，且相同 `event_id` 重发保存保持单条记录幂等。
- **跨节点登出秒级踢线**：跨节点推送通知正常送达；在节点 2 点击退出登录后，挂在节点 1 上的同一会话 WebSocket 收到下一条指令时立即返回 `unauthorized` 并断开。

### Fabric 分区与跨版本通知（`partition` 与 `notify-relay`）

在三个独立网络命名空间的 Linux 容器中，用 `iptables-restore` 切断节点 0 与节点 1/2 之间的内部通信端口 `7900/tcp` 与 `7901/udp`（外部 HTTP 与共享数据库仍保持连通）：

- **网络分区防双写**：断网期间通过节点 1 提交原本挂在节点 0 上的页面，只允许返回 409、带 `Retry-After` 的 503 或触发 `remount` 迁移（若直接返回普通 200 则判 FAIL）；迁移重挂保存后数据库始终只有唯一一行记录，孤立节点上的旧页面到期自动回收。
- **通知背压与跨版本安全丢弃**：`notify-relay` 验证分区期间调用 `/api/notice` 在 20s 内有界返回 204，网络恢复后自动恢复投递；将单台节点替换为旧协议版本（`LC_VERSION - 1`）二进制混跑时，跨版本转发帧被安全拒收并计入 `outcome="rejected"`，不干扰本机页面正常使用。

## C4 数据源断连与恢复

运行 `cargo xtask db-outage`，针对 5 种存储组合在 `N=1` 与 `N=3` 下依次执行容器强停（`docker stop -t 0`）、容器挂起（`docker pause`）与 `iptables` 丢包黑洞：

| 测试组合 | 业务库（SeaORM） | 后台任务存储 | 会话、缓存与共享限流 | 故障注入目标 |
|---|---|---|---|---|
| `postgres` / `mysql` / `tidb` | 对应 SQL 数据库 | 共用同一 SQL 库 | 独立 Redis（额外测一轮停 Redis） | 对应 SQL 库及附加 Redis |
| `redis` / `valkey` | PostgreSQL | 对应 Redis / Valkey | 共用同一 Redis / Valkey | 对应 Redis 或 Valkey |

- **故障期快速失败与自动摘流**：断库期间所有请求与任务提交均在 12s 内返回 503 或带候选任务 ID 的 504 `task_commit_unknown`；连续 3 次健康探测失败后 `/readyz` 自动翻转为 503（SQL 25s 内、Redis 17s 内），进程绝不崩溃退出。
- **恢复后免重启重连与 504 幂等对账**：数据库恢复后连接池自动重连，所有持久任务恰好执行成功一次；`postgres` 用例专门模拟「提交报文丢失（504）」场景，验证客户端携带原幂等键重试绝不产生重复任务。
- **周边能力自洽**：断库恢复后会话计数不回退、Cron 继续单点触发、`down` 维护模式不丢失、带键持久事件与站内信未发队列全部补齐送达；Fly 仪表盘某个报表从库故障时首页照常 200 打开，仅故障卡片局部显示重试按钮，库恢复后刷新即复原（若测试期间宿主机休眠导致系统时钟跳变超 5s，结果记为 `UNKNOWN`）。

## C5 慢盘

运行 `cargo xtask slow-disk`，在 `N=1` 与 `N=3` 下对底层 ext4 数据卷执行 3 轮每次至少 4s 的内核级文件系统冻结（`fsfreeze`）：

- **快速超时拒绝且集群不分裂**：磁盘卡死期间，提交任务在 3s 内有界返回 503 或 504，`/healthz` 保持 200，集群存活节点数 `kxed_fabric_live_nodes` 保持稳定，不发生健康节点误踢。
- **解冻自愈且无幽灵写入**：磁盘解冻后免重启自动恢复（TiDB 90s 内，其余后端 30s 内）；此前在冻结期收到 503 拒绝的幂等键，解冻后更换参数重提必须成功接纳，证明已放弃的超时请求绝不会在后台悄悄落盘。
- **Livecell 上传慢盘隔离**：冻结共享上传目录时，仅上传操作在 4s 内返回 504（慢速残缺请求体回 408），同进程其他普通页面仍在 2s 内正常响应；解冻后自动清理残余临时文件。

## C5b 磁盘写满

运行 `cargo xtask disk-full`，将单进程挂载的专用内存盘（tmpfs / RAM disk）彻底写满直至触发操作系统 `ENOSPC` 错误：

- **有界报错不挂死**：SQLite、PostgreSQL、无 binlog MySQL、Redis 与 Valkey 在 2s 内立即返回 503/504；开启 binlog 的 MySQL 与 TiDB 由任务准入超时（5s + 3s 余量）兜底截断返回。
- **释放空间后免重启恢复**：磁盘满期间进程保持存活，`/healthz` 与 `/readyz` 维持 200，日志明确打印 `Task storage backend call failed`；删除占盘文件释放空间后，无需重启进程即自动恢复 200 正常写入（立即报错型后端 20s 内恢复，阻塞型后端 90s 内恢复），504 重提无重复记录。

## C6 全能力混合负载

运行 `cargo xtask mixed-cluster`，在共用单个 SQLite 文件的 `N=1` 与 `N=3` 集群上同时跑满持久 Task、带键 `AuditEvent`、跨节点 WebSocket 推送/广播、每秒 Cron 与游戏房间计分。先用外部 `sqlite3` 强占 4s 写锁制造并发 503/504，再逐台注入超 5s 的 SIGSTOP 冻结与 SIGKILL 重启：

- **WebSocket 冻结唤醒精准判活**：冻结前建立两条静默连接，冻结期间发过一帧数据的连接在解冻后 100ms 窗口内被内核缓冲救活保留，全程静默的连接按读空闲超时准确断开（`read_idle` 计数精准加 1）。
- **全链路账本零差错**：故障恢复后，持久事件订阅者对每笔成功请求恰好落账一行（503 失败请求零行），`every_process` 在每个存活节点各跑一次，TCP/UDP 回显、单点 Cron、持久任务与房间积分全部无丢失、无重复、无 panic。

## T-DS Task 数据源分区

运行 `kxed-task-orchestrator --datasource-partition` 启动 3 节点集群（租期 3s）：当节点 2 正在执行长耗时写账本任务时，切断节点 2 与数据库之间的网络（节点 2 与其他应用节点之间的 Fabric 网络保持连通），持续超过 3 个租期后再恢复网络：

1. **先取消旧协程、再由新节点接管**：所有被其他健康节点接管的任务，节点 2 上原执行协程的取消时刻严格早于新节点的启动时刻，杜绝双节点并发写外部系统。
2. **外部账本严格单次落账**：每条任务在外部账本中恰好只有一行记录，且对应最终成功的那次 attempt。
3. **存储租约拦截迟到提交**：在 Redis/Valkey 测试中故意放宽连接超时，让节点 2 断网期间挂起的结算脚本在重连后送达服务端，通过 `MONITOR` 实证迟到提交被 Lua 租约校验精准拦截，已完成任务状态不被篡改。

## D-F dispatch 执行进程故障

运行 `kxed-dispatch-orchestrator --faults`，由调用节点 1 向唯一执行节点 0（`dispatch.timeout = 3s`）并发发起 8 个已进入函数体内部执行的远程调用，随后对节点 0 注入 SIGKILL 或 SIGSTOP：

- **错误分类诚实准确**：8 个已开始执行的在途调用全部在 `timeout + 1s` 内返回 `dispatch_interrupted` 或 `dispatch_timeout`，且错误分类严格标记为 `Indeterminate`（结果未知），绝不误报成「确定未执行（`NotExecuted`）」，防止上游盲目重发非幂等扣款操作。
- **后续路由快速收敛**：节点 0 被 SIGKILL 后，新发起的调用在 30s 内稳定返回 `NotExecuted`（无可用执行节点）；节点 0 被 SIGSTOP 暂停后再发 SIGCONT 恢复，新调用自动恢复正常执行。

## 停机、滚动发布与新旧版本混跑

生产发版与节点替换的平滑性通过三层递进测试保障：

1. **进程级摘流排空（`shutdown-load`）**：验证先让探针摘流、再发 SIGTERM 时，单机与多机在途请求和后台任务零报错排空退出。
2. **Kubernetes 控制器滚动（`k8s-rolling`）**：在真实 K8s 环境验证 Deployment 滚动替换、EndpointSlice 异步传播、`server.shutdown.drain_delay` 缓冲掩护以及新 Pod 自动组网恢复 quorum 的完整流程。
3. **跨版本新旧节点混跑（`upgrade-mix`）**：将上一版镜像与当前 HEAD 镜像混跑组网，逐阶段核对持久任务、504 幂等重提、Cron、持久事件与房间结算零异常；当 `HELLO_VERSION` 保持兼容而前端协议 `LC_VERSION` 递增时，验证跨版本页面转发与通知帧被双向安全拦截，待全部节点升级完毕后旧页面自动重挂恢复且用户登录态不掉线。
