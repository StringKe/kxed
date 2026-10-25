# 故障与恢复场景

本文写真实应用进程上的故障注入场景：每个场景的对象、注入方式、流程与判据。框架内部多进程门禁（Fabric 的 O 系列、Resident 的 R 系列）的判据在 [性能与容量验收](BENCH.md)，各场景当前的运行状态与记录在 [故障矩阵](FAULT-MATRIX.md)。

## 场景索引

| 场景 | 必须证明 | 命令入口 |
|---|---|---|
| 带负载的 SIGTERM 停机 | N=1 full-backend 在 2 路每 40 ms 一次的 `GET /`、2 条持续回显的 WebSocket、一个执行中的 2.5 s 持久 Task 与一个在途的 `/tasks/{id}/result` 长轮询下收到 SIGTERM：20 s 内退出码 0；长轮询以 200 拿到 `succeeded`；WebSocket 收到服务端 Close 帧而不是 reset；SIGTERM 之前发出的 HTTP 请求只见 200 或 503，之后发出的还允许连不上或零字节关闭，任何时刻出现其他状态码或被截断的响应即 FAIL；同一 SQLite 库上重启的进程读到两个 Task 均为 `succeeded`，执行中那个的结果值正确 | `cargo xtask shutdown-load` |
| 本地滚动替换 | 按 `deploy/k8s/app`（3 副本、quorum 2、`maxUnavailable: 1`、`maxSurge: 0`）逐个副本：先从进程内负载均衡池摘除，停 1 s 代替 preStop，SIGTERM 后 20 s 内退出码 0，同端口拉起替换进程，三节点收敛且放置面不 degraded 后加回池；全程 2 路负载只见 200，相邻成功响应间隔不超过 2 s，每轮替换前提交的持久 Task 全部 `succeeded`；每轮替换前在该副本上建一条绑定 `user:<subject>` 的 WebSocket，经另一副本 push 到它直到收到，SIGTERM 时这条连接收到服务端 Close，进程退出后 10 s 内经另一副本 push 到这个 uid 得到 404 `no_route`（期间只允许 503 与 504 `push_unconfirmed`，200 即失败），替换进程就绪后经另一副本和替换进程本身 push 仍是 404 `no_route` | `cargo xtask shutdown-load` |
| 新旧版本混跑 | 基线 revision 与 HEAD 各一个 full-backend image，三个容器共用同一 named volume 里的 SQLite Task 库与业务库，以及一个 Fabric 集群（quorum 2）。两个 revision 的 `HELLO_VERSION` 与 Task `ENVELOPE_FORMAT` 都相同：逐台 SIGTERM 后换成 HEAD，HEAD 进程加入且全集群 `kxed_fabric_hello_version_mismatch_total` 为 0。`HELLO_VERSION` 不同：第一个 HEAD 进程自身的 mismatch 计数增长且 `/readyz` 持续 503，随后整批替换；基线 revision 已含 gossip 版本诊断时，其余进程的计数同样增长。版本相同却互相拒绝，或版本不同却组成集群，都判 FAIL。只有 `ENVELOPE_FORMAT` 不同：不先换一台观察，先核对一轮让在途 Task 跑完，再停掉全部基线进程、整批换成 HEAD；Hello 与信封格式都不同时，Hello 拒绝确认之后同样先排空再替换其余进程。每个稳定状态的判据见 [停机、滚动发布与新旧版本混跑](#停机滚动发布与新旧版本混跑) | `cargo xtask upgrade-mix run --base <rev>` |
| kind 滚动发布 | 单节点 kind 集群按 `deploy/k8s/app` 原清单（3 副本、quorum 2、`maxUnavailable: 1`、`maxSurge: 0`、preStop `sleep 5`、宽限 25 s）部署，PostgreSQL Task 存储与 Redis 由 `kustomize-prepare` 提供；宿主经 kind 端口映射与 NodePort（kube-proxy 按连接选 endpoint）持续 2 路每 40 ms 一次 `GET /`，并每 700 ms 提交一个 3 s 持久 Task，执行 `rollout restart` 直到旧 Pod 全部退出：全部请求与提交只见 200，出现其他结局时报告失败数、时间窗及相对 restart 的位置后 FAIL，相邻成功响应间隔不超过 2 s；每个旧 Pod 由 kubelet 记录退出码 0，从删除请求到容器结束不短于 preStop、不长于宽限期，没有 `FailedPreStopHook` 事件；每个旧 Pod 在 EndpointSlice 中失去 ready 的时刻距 watch 看到其删除不超过 preStop；三个 Pod 全部换新，滚动期间提交的持久 Task 在 90 s 内全部 `succeeded` 且结果值正确 | `cargo xtask k8s-rolling` |
| 账号长连接 | Resident 持有的外部长连接在冻结、SIGKILL 与接管后前任不再发心跳、旧连接按时关闭，判据见 [C1](#c1-账号长连接) | `kxed-resident-orchestrator account` |
| 游戏房间集群结算 | full-backend `GameRoom` 在 N=1 冻结与重启、N=3 SIGSTOP 与 SIGKILL 下每分只落账一次，每个回合只有一个结算 Task 且亲和转发全部执行成功，判据见 [C2](#c2-游戏房间) | `cargo xtask rooms-cluster` |
| Fly 多租户后台 | `examples/fly-tenant` 在 N=1 与 N=3 下经真实表单与 CSRF 登录，TOTP 码只能使用一次，同一账户按失败次数限流；订单按租户与行级规则读写，总数只统计本租户；SIGKILL 后 session 仍有效，重挂带回表单快照且重放幂等，WebSocket 可经非 owner 进程代理并收到 owner 的推送，另一进程上登出后页面收到 `unauthorized` 并关闭，SIGSTOP 期间重提同一订单只落一行；SIGTERM 的 owner 以 0 退出，代理 WebSocket 收到 remount 信号，重挂后保存只一行；owner 与其他进程 Fabric 分区时重提同一订单只一行，旧 page 在 `resume_idle_timeout` 内回收，判据见 [C3](#c3-fly-多租户后台) | `cargo xtask fly-cluster host`、`cargo xtask fly-cluster partition` |
| 数据源断连与恢复 | external 模式的 full-backend 在 PostgreSQL、MySQL、TiDB、Redis、Valkey 五个格子与 N=1、N=3 下经历数据源 stop、pause 与黑洞（黑洞需 `KXED_DB_OUTAGE_NETFILTER_IMAGE`）：请求在 12s 内以 503 失败（确认未知时提交为带 TaskId 的 504），`/readyz` 在推导上限内转 503，进程存活；数据源回来后不重启即恢复，持久 Task 各自恰好成功一次，504 按原键重提只落一个 Task，故障下维护状态保持且恢复后 `up` 跟上，session 计数不丢不重，Cron 恢复后继续接纳且每个 occurrence 只有一个 Task，带 key 的 durable 发布重发后每个订阅者恰好一行；postgres、mysql 与 tidb 格子另跑 notify outbox 的交还与恢复，以及 fly-tenant 的 cookie 登录、保存与撤销，postgres 与 mysql 另跑 Fly 仪表盘，判据见 [C4](#c4-数据源断连与恢复) | `cargo xtask db-outage` |
| 慢盘 | full-backend 在 N=1 与 N=3 下，SQLite Task 库所在 loop ext4 卷周期 fsfreeze：冻结期间提交在 3s 内以 503 或带 TaskId 的 504 有界失败，`/healthz` 为 200，存活成员数不降；解冻后不重启即恢复，504 按原键重提只落一个 Task，503 的键换内容重提被接纳（放弃的积压不落盘）。只覆盖 Task，Livecell 慢盘路径覆盖不到；仅 Linux root，其余环境 UNKNOWN，判据见 [C5](#c5-慢盘)；SQL 与 Redis/Valkey 服务器侧慢盘没有运行，登记在 [sql-slow-disk](KNOWN-ISSUES.md#sql-slow-disk) 与 [redis-slow-disk](KNOWN-ISSUES.md#redis-slow-disk) | `cargo xtask slow-disk` |
| 磁盘写满 | 单进程 full-backend 的 Task 存储所在卷写满后（SQLite 文件，或 PostgreSQL、MySQL、Redis、Valkey 专用容器的数据目录），提交在 2s 内以 503 或带 TaskId 的 504 立即失败，存储错误计数增加，`/healthz` 与 `/readyz` 保持 200，日志有 `Task storage backend call failed`；释放空间后不重启即恢复，504 按原键重提只落一个 Task；开 binlog 的 MySQL 与 PD 加 TiKV 的 TiDB 让写入等空间，提交在 admission 期限加 3s 内有界失败，释放空间后 90s 内恢复，判据见 [C5b](#c5b-磁盘写满) | `cargo xtask disk-full [sqlite\|pg\|mysql\|mysql-binlog\|tidb\|redis\|valkey]` |
| 全能力混合负载故障 | full-backend 在持续的 Task、Event、push、广播、房间计分与 Cron 负载下，先由外部 `sqlite3` 持共享库写锁，让 Event 发射同时出现 503 与 504，再对 N=1 与 N=3 逐个进程 SIGSTOP 与 SIGKILL：负载只见 200、503、连接失败、Task 提交与 Event 发射的 504、离线 push 与确认未知的 push，504 按原键重提只落一个 Task，`AuditEvent` 的 durable 订阅按发射对账恰好一次、`every_process` 订阅在每个存活进程各一次；冻结跨过 WebSocket 读空闲期限后，冻结期间发过帧的连接继续收 push，没发过的被关闭；恢复后 WebSocket 跨进程 push、TCP、UDP 可用，Cron 单点触发，接纳的 Task 全部成功，房间不重复入账，判据见 [C6](#c6-全能力混合负载) | `cargo xtask mixed-cluster` |
| Task 数据源分区 | 一个进程与数据源之间切断时，接管前旧 handler 已撤销、每个 TaskId 只有一次已提交的外部副作用、恢复后终态不变，判据见 [T-DS](#t-ds-task-数据源分区) | `kxed-task-orchestrator --datasource-partition`、`cargo xtask reliability --only task-partition` |
| dispatch 执行进程故障 | `#[dispatch]` 调用在执行进程里跑到一半时执行进程被 SIGKILL 或 SIGSTOP：调用方在 `dispatch.timeout` 内得到「可能已执行」的错误，之后的调用按分类收敛，判据见 [D-F](#d-f-dispatch-执行进程故障) | `kxed-dispatch-orchestrator --faults` |

## C1 账号长连接

C1 账号长连接由 `kxed-resident-orchestrator account` 运行，只支持 local 放置。node 的 `Account` 实体在 `activate` 里连上 orchestrator 内置的假账号服务，发送带 fence 与 pid 的 HELLO，再在后台每 20ms 发一次心跳。心跳循环按 [`RESIDENT.md` 第 3.3 节](RESIDENT.md#33-归属失效信号)的写法编写：与 `lost()` 竞争，每次写之前先调用 `is_lost()`。假账号服务只记录，不踢连接。N=1 依次执行冻结 2s 后恢复、SIGKILL、跨过秒边界后同身份重启。N=3 依次执行 owner SIGSTOP、其余进程接管、500ms 后 SIGCONT、对当前 owner 执行 SIGKILL、SIGTERM 清退。

判定按同一账号前后两次激活的交接逐对计算：

- fence 必须严格递增。
- 后继 HELLO 之后，前任的心跳数必须为 0。
- 旧 owner 恢复运行后，旧连接须在 1s 内关闭。
- SIGKILL 后旧连接须在 2s 内关闭。
- 进程退出后不得残留打开的连接。

冻结期间内核仍保持旧连接打开，这段重叠（`overlap_ms`）与后继连上的时刻（`connect_after_signal`）只报告，不参与判定。

## C2 游戏房间

C2 游戏房间由 `cargo xtask rooms-cluster` 运行，对象是真实 full-backend 进程上的 `GameRoom`，多个进程共用同一个 SQLite Task 库。N=1 依次执行冻结 2s 后恢复、SIGKILL 后同端口重启。N=3 依次执行：逐个冷激活 12 个房间并记录 owner，对最忙进程 SIGSTOP，恢复后等激活稳定，再对最忙进程 SIGKILL。每个窗口经存活进程投递计分，等全部房间封盘落账。SQLite 的锁属于进程，被冻结的进程若正持有共享库的写锁，存活进程的结算提交会一直等到 SIGCONT，冻结期间无法落账；这是单机共享 SQLite 文件的性质，不是被测合同。因此 SIGSTOP 生效后读 `/proc/locks`，被冻结进程在库文件、`-wal` 或 `-shm` 上持有 `WRITE` 锁时先 SIGCONT，20ms 后再冻结，重试次数打印在输出里；没有 `/proc/locks` 的系统直接冻结，可能遇到这种等待。判定如下：

- 同一 fence 内，`settled` 恰好等于上次落账、上窗口末尾残留计分与本窗口计分之和。
- fence 变了，`settled` 只等于新激活收下的计分。旧激活的迟到回执不入账。
- 任何时刻 `settled` 超过期望即判重复入账。
- 计分结局未知时不重发：响应体 `error` 为 `resident_interrupted`、`resident_reply_undeliverable`、`resident_timeout` 或 `resident_panic`（`ResidentCallError::may_have_executed()` 的结局，按 code 判定）时，这笔分计入该房间的未知额，投递继续下一个房间。同一 fence 内 `settled` 落在 [期望, 期望 + 未知额] 即算落账，超过上限判重复入账；fence 变了，未知额与上窗口末尾残留计分一样只留在旧激活。每个窗口落账后未知额清零，输出打印每个窗口的未知笔数。
- N=1 与 N=3 在全部 `/readyz` 返回 200 时 `kxed_placement_takeover_settled` 已为 1：承载 Resident 的进程在接管门控第一次放行前 `/readyz` 返回 503。
- 全部 `/readyz` 返回 200 之后，每个房间的第一次调用直接返回 200，不在 HTTP 层重试。
- 冷激活时每个房间只在一个进程上增加 `kxed_resident_instances`。
- 共享库里的持久结算 Task 由任一进程领取，`kxed_task_start_total` 记在领取方，领取者按亲和转发回 owner。首个窗口里全集群新开始的 Normal Task 数等于房间数。
- 首个窗口和 SIGCONT 后的稳态窗口里，`kxed_task_remote_execute_total` 除 `executed` 以外的结局都不增加。
- SIGSTOP 与 SIGKILL 都至少有一个房间换到新激活。

## C3 Fly 多租户后台

C3 Fly 多租户后台的本机段由 `cargo xtask fly-cluster host` 运行，对象是真实 `examples/fly-tenant` 进程；不带参数的 `cargo xtask fly-cluster` 依次运行本机段与下文的分区段。所有进程共用一个 SQLite 文件，其中保存账户、登录限流计数、TOTP 与恢复码、cookie session、认证记录和订单。种子账户密码每轮随机生成，经 `KXED__FLY_TENANT__SEED_PASSWORD` 传给进程；起集群前先运行 `kxed-example-fly-tenant migrate up`，再由 `kxed-example-fly-tenant db seed --force` 写入种子账户，服务进程启动只迁移。N=1 与 N=3 先执行同一组流程，账户轮流落在不同进程上：

1. alice、bob、carol 用真实表单登录，每一步都先取 CSRF。
2. dave 用 TOTP 完成两步验证。
3. 三人各经 Livecell 事件新建一条订单。
4. bob 保存 alice 的订单，然后执行租户隔离检查与总数检查。
5. 最后 bob 连续输错 5 次密码。

N=1 在列表检查之后对唯一进程 SIGKILL，并用同端口重启。N=3 在列表检查之后依次执行：

1. 在另一进程 GET 同一 session 的页面。
2. 对 bob 页面所在进程 SIGSTOP（冻结时机同 C2，避开共享 SQLite 文件的写锁），在存活进程重新登录并重提同一订单，然后 SIGCONT。
3. bob 的页面属于进程 1，WebSocket 经进程 2 代理，对进程 1 发 SIGTERM；重挂后经进程 2 保存，然后用同端口重启进程 1，等三个进程都就绪。
4. alice 的 WebSocket 连在进程 2，页面属于进程 0；alice 在另一页保存一条订单，然后对进程 0 执行 SIGKILL。
5. carol 在进程 1 重新登录，页面与 WebSocket 都在进程 1，同一 session 在进程 2 登出。

判定如下：

- 登录、两步验证与切换租户都返回 303，并跳到预期位置。同一个 TOTP 码在另一进程上重放返回 401。
- bob 打开 alice 订单的编辑页只看到 `Access denied`。bob 带新值发出的保存事件不改变 alice 的订单。
- carol 的列表里没有 acme 的行。carol 打开 `/t/acme/orders` 返回 403 或 404。carol 在 globex 下按 id 打开 acme 订单的详情或编辑页，只看到 `Record not found`。carol 切换到 acme 返回 404 `NotMember`。
- 每个租户列表页汇总（标签 `Orders in tenant` 后的数字）等于本轮在该租户创建的订单数。
- 连续 5 次错误密码都返回 401。第 6 次返回 429，此时正确密码也返回 429。
- SIGKILL 之后原 cookie 仍能打开列表，session 没有随进程丢失。
- 旧 page 拿到 remount 信号。N=1 重启后也可以直接返回 404 或 410。
- 带表单快照的重挂返回新 page，快照里的 reference 回到页面上。同一 `(page, event_id)` 重挂两次返回同一个 token。N=3 下新 page 的 tag 不再是被杀进程的 tag。
- 同一次保存重放两次，列表里该 reference 只有一行。
- 另一进程上 GET 首屏得到的 page tag 是 session owner 的 tag。
- 经进程 2 的 WebSocket 向进程 0 的 page 发字段更新成功。alice 调 `POST /api/notice`，handler 按收件人发出的会话通知由进程 0 推出，经进程 2 代理的这条 WebSocket 收到带 `livecell-notifications` 的推送帧。SIGKILL 进程 0 之后，alice 在进程 2 上重挂，再经新 WebSocket 保存。
- carol 在进程 2 登出后，进程 1 上这条 WebSocket 的下一条命令收到错误码 `unauthorized` 的回执，随后连接关闭。
- SIGSTOP 期间发给被冻结 page 的保存只报告结局。SIGCONT 之后把同一条消息再发一次，SIGSTOP 场景的 reference 在列表里仍然只有一行。
- SIGTERM 后进程 1 在 20 s 内以退出码 0 结束。同一条代理 WebSocket 上的下一条命令拿到 remount 信号（reason 为 `gone` 或 `unavailable`），连接不能被关掉。重挂得到的 page tag 不是进程 1 的 tag，同一次保存重放两次后 `C3-DRAINED` 只有一行。

C3 分区由 `cargo xtask fly-cluster partition` 运行，需要 `KXED_FLY_CLUSTER_NETFILTER_IMAGE`（取 `kxed-test-netfilter:local`，构建命令 `docker compose --profile tools build netfilter`），未设置时记 UNKNOWN。fly-tenant 先在 Linux 容器里构建（也可用 `cargo xtask fly-cluster linux-build` 单独构建）：`KXED_FLY_CLUSTER_RUST_IMAGE` 默认为 `<KXED_SERVICES_REGISTRY 或 docker.io>/library/rust:1.98.1-bookworm`，产物写入具名卷 `kxed-fly-cluster-target`，不碰本机 `target/`。三个进程各占一个容器，容器在本轮新建的 `172.30.X.0/24` 网络上用固定 IP，HTTP 与 management 端口只发布到宿主 127.0.0.1。三个容器经一个具名卷共用同一个 SQLite 文件。分区规则同 [R10](BENCH.md#35-resident-多进程门禁)：辅助容器共享实例的网络命名空间，用 `iptables-restore` 只丢 7900/tcp 与 7901/udp 的入站。进程 0 丢来自 1、2 的包，1 与 2 各丢来自 0 的包，HTTP 与业务库都不断。流程与判定：

- alice 在进程 0 登录并打开新建页 P，经进程 1 发字段更新成功。
- 切断后立即经进程 1 对 P 发保存。结局只能是三种之一：409 不带 `Retry-After`（不是 revision 不符）、503 带 `Retry-After`、200 带 remount 信号。普通的 200 成功判 FAIL。
- 经进程 1 带表单快照重挂（窗口 60 s），新 page 的 tag 不是进程 0 的。在新 page 上保存成功。
- 用 P 铸造时的 cookie 直接向进程 0 对 P 重发同一条保存。保存成立，或者回带 `Retry-After` 的 503，或者回 remount 信号，都算通过。`C3-PARTITION` 在列表里只有一行。
- 清空规则后三个进程都看到 3 个存活成员，经进程 0 与进程 1 查看，`C3-PARTITION` 都只有一行。
- 之后不再向 P 发命令。进程 0 的 `kxed_livecell_pages` 在 P 最后一条命令之后 `resume_idle_timeout` 300 s 加 `sweep_interval` 30 s 再加 30 s 之内归零，再探一次 P，得到 remount 信号或 404、410。
- 结束时对每个容器 `docker stop -t 30`，退出码都为 0。

## C4 数据源断连与恢复

C4 数据源断连与恢复由 `cargo xtask db-outage` 运行，对象是 `KXED_ENV=external` 的真实 full-backend 进程。harness 为每个格子和每个进程数新建专用容器：名字带 `kxed-c4-` 前缀，连接地址由 harness 选定，密码每轮随机，结束或失败时连同匿名卷删除，不操作其他容器。Redis 与 Valkey 使用 AOF `always` 和 `noeviction`。TiDB 使用官方镜像的单进程 unistore 模式，无密码 root 连自带的 `test` 库，数据留在容器文件系统里，stop 后仍在。五个格子如下，每格 N=1 与 N=3 各跑一次：

| 格子 | SeaORM | Task 存储 | Redis plugin、session 与共享限流 | 故障主体 |
|---|---|---|---|---|
| postgres | PostgreSQL | 同一 PostgreSQL | Redis | PostgreSQL |
| mysql | MySQL | 同一 MySQL | Redis | MySQL |
| tidb | TiDB | 同一 TiDB | Redis | TiDB |
| redis | PostgreSQL | Redis | 同一 Redis | Redis |
| valkey | PostgreSQL | Valkey | 同一 Valkey | Valkey |

数据源镜像按 `KXED_SERVICES_REGISTRY`（进程环境优先，其次仓库根 `.env`）从 Docker Hub 镜像源拉取，没设时直连 Docker Hub。

进程配置取 external overlay 与各 plugin 默认值，只覆盖八项：`server.http.handler_timeout = 10s`（默认 30s，缩短 hang 场景的等待），`database.health_check_interval` 与 `redis.health_check_interval` 为 `1s`（external 为 `30s`），`redis.reconnect_max_backoff = 2000ms`（external 为 `30s`，缩短恢复时等 Fred 下一次退避重连的时间），`tasks.storage.lease_duration = 6s`，`tasks.storage.poll_interval = 100ms`，`notify.poll_interval = 2s` 与 `notify.lease_duration = 8s`（缺省 500ms 与 30s，带 `.within` 的发送不叫醒 relay，行最迟 2s 后才被领取，故障才有机会落在投递之前）。N=1 与 N=3 各用自己的容器、端口与临时目录，同时运行。流程：

1. 基线：首个进程签发 session cookie，随后带同一 cookie 逐个进程访问 `/plugins`，计数跨进程连续递增。随后首个进程 `POST /cron/tick` 建每秒触发的 Cron 计划（schedule id 由内容派生，各进程同一个）。
2. 对故障主体依次注入 `docker stop -t 0`、`docker pause` 与黑洞。注入前提交 6 个持久 `SleepTask`，时长 0.5s 到 10s，短的在故障前结束，长的跨越故障；首个进程再发一次带 `Idempotency-Key` 的 `POST /audit`（动作文本与 key 相同）。故障中发两轮探测，每轮里每个进程的 `/plugins` 与 Task 提交同时发出，上一轮全部结束后才发下一轮，随后等 `/readyz` 转为 503；转 503 后每个进程同时再各发一次带新 key 的 `/audit`。
3. `docker start`、`docker unpause` 或撤销黑洞规则，等容器内客户端经 TCP 探测成功后开始计时：全部进程 ready、`/plugins` 逐个成功、每个进程都能提交新 Task，再等全部 Task 终态。全部 Task 终态后，按原 key 把每次 `/audit` 重发到 200。
4. SQL 格子另外对 Redis 执行 `docker stop -t 0`，按同样流程恢复。external overlay 配了 `redis.url` 并写了 `security.rate_limit.backend = "redis"`，限流因此在 Redis 里共享，Redis 故障时公开路由按 `rate_backend` 返回 503，所以故障中的 Task 提交与 `/plugins` 同样必须有界 503；故障前提交的 Task 存在 SQL 里，照常恰好成功一次。
5. 每个格子在故障主体恢复之后再注入同一种故障一次，跑维护状态一步：命令进程（只带数据源连接串与密钥，不带集群键）执行 `down --force`，输出的 scope 是 `shared`，全部进程在 `database.health_check_interval`（1s）加一次读取期限（上一步故障刚恢复时再加恢复上限，进程里的连接池可能还在换连接）（`tasks.storage.connect_timeout` 5s）与 5s 余量内对业务路径回 503 `maintenance`；注入故障后维护状态保持：业务路径仍回 503 `maintenance` 且不超过 12s，`/healthz` 回 200，持续 12s（两轮读取间隔加连接期限），让控制行读取至少失败两轮再核对一次；故障撤销、`/readyz` 回 200 后执行 `up`，全部进程在同一上限内业务路径回 200。
6. postgres、mysql 与 tidb 格子再对故障主体注入同一种故障，跑 notify 一步，判据见下。postgres 格子再跑确定性的提交未知一步，最多重试 3 次直到出现 504：stop 下后台持有 `kxed_task_records` 的排他锁 5s，写入在服务端排队，接纳期限（`tasks.admission_timeout = 2s`）到期时事务回滚，得到带候选 TaskId 的 504 `task_commit_unknown` 而原写入没有落盘，按原键重提后候选查不到（replaced）；黑洞下改为丢弃数据源发出的含 COMMIT 的报文（iptables string 匹配），COMMIT 已执行而应答到不了进程，原写入落盘，重提返回候选 id（landed）。
7. 全部进程以 SIGTERM 在 20s 内以 0 退出。

postgres、mysql 与 tidb 三个格子在 full-backend 之后再跑 fly-tenant：N=1 与 N=3 的 `examples/fly-tenant` 进程以 `KXED_ENV=production` 连本轮新建的同种库，业务库同时承载账户、cookie session、认证记录与订单，三种故障各跑一次，判据如下。

- 故障前 alice 登录并经 Livecell 保存一张订单，carol 登录后登出，留下她登出前的 cookie；alice 再挂起一个新建订单页与一个首页仪表盘页。
- 故障期间，每个进程上 alice 的订单列表、carol 登出前 cookie 的列表与登录页都在 12s 内以 503 结束（冻结与黑洞时还允许 handler 期限的 504），挂起的新建订单页上的保存与挂起的首页仪表盘上的刷新同样如此（认证与 session 在同一个业务库里，请求在认证层以 503 `authentication_unavailable` 结束，到不了卡片取数）；`/readyz` 在推导上限内转 503，进程存活。
- 恢复后不重启：`/readyz` 回到 200，alice 的同一 cookie 读到原订单；挂起页按同一 `event_id` 重放保存，成功且这张订单只有一行；carol 登出前的 cookie 仍被拒绝；bob 新登录并保存一张订单；全部进程停机以 0 退出。故障撤销后再跑一次维护状态一步，用业务库承载的控制行。

postgres 与 mysql 两个格子最后跑 Fly 仪表盘：fixture `tools/xtask/tests/fixtures/fly-dashboard` 的账户、session 与认证记录放在临时目录的 SQLite 里（`database.url`，WAL），首页 6 块卡片只读具名连接 `database.connections.reports`，连本轮新建的同种库，卡片数比并发上限 `WIDGET_LOAD_CONCURRENCY`（4）多 2。N=1 与 N=3 各跑三种故障，故障只打在 reports 库上，判据如下。

- 故障前 alice 用 `fly` 运维命令开户后登录，首页刷新时 6 块卡片都取到读数。
- 故障期间，每个进程新进入的首页在 12s 内以 200 出页、卡片带 `data-state="loading"`；在新进入的页面上刷新，回执里 6 块卡片都带 `data-state="error"`，耗时不超过整轮期限 `WIDGET_ROUND_TIMEOUT`（10s）加 2s；单块重试回执里这块卡片带 `data-state="error"`，耗时不超过单卡期限 `WIDGET_LOAD_TIMEOUT`（5s）加 2s；进程存活。故障前取到过读数的卡片读取失败时只标为过期并保留读数，所以错误态在故障中新进入的页面上核对。
- 恢复后不重启：在恢复上限内刷新，6 块卡片都取到读数；全部进程停机以 0 退出。

连接地址有两种。默认是宿主 127.0.0.1 上 harness 选定的发布端口。设置 `KXED_DB_OUTAGE_DOCKER_NETWORK=<docker 网络名>` 时，容器接入该网络并用 `--ip` 固定地址（从网段第 64 个主机地址起递增分配，不复用；`docker start` 会给未固定地址的容器换 IP），进程直接连容器地址与服务端口，不经端口代理与 DNAT。直连模式要求 harness 运行在能路由到该网络的 Linux network namespace 里，例如 Docker 主机或 VM 的 host 网络。

黑洞由一个辅助容器注入：它以 `--network container:<数据源容器>` 共享数据源的网络命名空间，持 `NET_ADMIN` 执行 `iptables -I INPUT -p tcp --dport <服务端口> -j DROP`，撤销时 `-D` 同一条规则，数据源容器本身不获得改防火墙的权限。与 pause 不同，数据源内核不再确认报文，已建连接和新建连接都得不到任何应答。镜像由 `KXED_DB_OUTAGE_NETFILTER_IMAGE` 指定，须是提供 `iptables` 的本地镜像；未设置时黑洞格子不运行，输出 `UNKNOWN`。规则依赖 Linux netfilter，Docker Desktop 与 OrbStack 的容器也运行在 Linux 内核里，同样适用。

Fred 连接（Redis plugin、session 与 Redis/Valkey Task 存储）在 Linux 上设 `TCP_USER_TIMEOUT`，取值为 `redis.command_timeout` 与 `tasks.storage.connect_timeout`，在 C4 中都是 5s；sqlx 连接没有这个选项，SQL 格子不涉及它。经端口代理连接时，代理在本机确认报文，客户端内核看不到丢包，这时覆盖的是 Fred unresponsive 检查与各期限。`TCP_USER_TIMEOUT` 只在 Linux 客户端直连容器地址时被黑洞触发，即 redis 与 valkey 格子在直连模式下运行；其他运行方式不能证明这条路径，记 UNKNOWN。

判定如下，括号里是上限的推导：

- 故障中 `/plugins` 返回 503，Task 存储故障时提交返回 503；语句已经发出后才失败时存储报告确认未知，提交返回 504 `{"error":"task_commit_unknown","task_id":...}`，同样算有界失败。每次耗时不超过 12s（handler timeout 10s 加 2s）。pause 与黑洞下 SeaORM 在已取得的连接上 ping 没有客户端期限，这条 `/plugins` 请求由 `server.http.handler_timeout` 取消并返回 504，挂在同类连接上的 Task 提交同样返回不带 TaskId 的 504，不进对账；其余路径由 `acquire_timeout`、Redis `command_timeout` 或 `tasks.admission_timeout` 更早结束。
- `/readyz` 对全部进程转为 503。合同见 [`PLUGIN.md`](PLUGIN.md) 的 `not_ready_soft`：SeaORM 与 Redis plugin 连续 `health_check_failure_threshold`（3）次探测失败才降级，只摘 readiness，不关 admission；Task 存储故障本身不改变 readiness，见 [`STORAGE.md`](../capabilities/task/STORAGE.md)。上限是 `(3 + 1) × 一轮探测 + 5s`，SQL 一轮为 `interval + 2 × health_check_timeout`（业务池 ping 超时后再用独立探测池复查），Redis 一轮为 `interval + health_check_timeout`，即 SQL 25s、Redis 17s。
- 故障中与恢复后所有进程都存活。
- 恢复上限从容器重新就绪算起。SQL 为 `acquire_timeout + interval + 2 × health_check_timeout + 5s`，即 15s。Redis 要等 Fred 的下一次退避重连，为 `reconnect_max_backoff + connect_timeout + interval + health_check_timeout + 5s`，即 15s。黑洞期间 TCP 重传间隔按指数退避，规则撤销后下一次重传最迟在故障持续时长之后才到，黑洞的恢复上限与 Task 上限各加上本次故障持续时长。
- Task 上限为恢复上限加租期 6s、最长 sleep 10s 与 5s，即 SQL 与 Redis 都是 36s。故障前后提交的每个 Task 终态都是 `succeeded`，结果等于提交的毫秒数，每个进程读回同一结果。全集群 `kxed_task_start_total{mode="normal",trigger="now"}` 的增量不小于 Task 数；多出的执行来自租约丢失后的重新领取，或确认丢失但已经接纳的提交，只报告。
- 每次 Task 提交带本轮唯一的 `Idempotency-Key`。故障中收到 504 的提交在恢复后用原键原样重提，得到 TaskId R：R 等于 504 里的候选 id（原写入已落盘），或者 R 成功之后经任一进程查候选 id 都是 404（原写入没有落盘）。候选 id 查得到而 R 不同，说明同一个键产生了两个 Task，判失败。候选 id 只在重提被接纳之后查：确认未知窗口内的 404 不是结论，已开始的写入可能在故障恢复后才提交；重提被接纳后唯一键约束保证候选不会再出现。两种结局分别计数，以 `task_commit_unknown landed=<n> replaced=<n>` 报告。
- session 计数不回退，成功应答的计数等于上次加一。5xx 应答不保存 session，但 hang 场景里写入可能在命令超时后才生效，所以每次失败给下一次成功留一个跳号额度，跳号数以 `session_skipped` 报告。
- 恢复后 45s 内各进程 `kxed_task_cron_occurrence_total{outcome="accepted"}` 的总和超过数据源恢复时的值，`GET /cron/{id}/runs` 的行数超过故障前（45s 是 tick 每秒到期后留给多轮扫描与租约接手的余量）；账本按 TaskId 去重，同一 occurrence 出现第二个 TaskId 即判失败。两组数以 `cron_accepted`、`cron_runs` 报告。
- 维护状态：`down` 之后，全部进程的业务路径回 503 `maintenance`，故障期间状态保持（读取控制行失败时沿用上一次的结论），`/healthz` 回 200；`up` 之后不重启即回到 200。Task 存储承载（full-backend 的 SQL 与 Redis、Valkey 格子）与 `database.url` 业务库承载（fly-tenant 格子）各跑一格，输出 `maintenance PASS entered=.. lifted=..`。
- notify：收件人的 WebSocket 连在第一个进程上，故障前发 3 条带 `.within` 的在线推送并等它们送达，再发 6 条后立即注入故障（输出的 `pending_at_fault` 是此刻还没收到的条数）。故障前最后一批通知发出后立即注入故障，故障时 outbox 里必须还有未投递的行（`pending_at_fault` 大于 0）。故障中新的发送在上限内回 5xx（503、语句发出后连接丢失的 504，或失效连接上的 500），不回 200，relay 的 `kxed_notify_relay_round_failure_total` 在恢复前增长；恢复后发出的每条通知都送达，按 `body.id` 去重后不缺。得到 504 的那次发送写入是否生效未知，晚到的那条以 `unconfirmed_extra` 报告。投递至少一次，推送之后、结算之前遇到数据库故障的行会重推，重复条数以 `duplicates` 报告，不判失败。
- 504 `task_commit_unknown` 的判据以 `landed` 与 `replaced` 之和为准：整轮含 postgres 格子而两者都为 0 时 `cargo xtask db-outage` 非零退出并报 UNKNOWN，不计 PASS；只跑其他格子时不要求这条判据。
- 主机休眠时本机单调时钟停走，墙钟与容器里数据源的时钟照走：存储时钟按休眠时长前跳，保留期与租约按存储时钟提前到期，各项期限也不再对应真实耗时。某个组合失败而它运行期间墙钟比单调时钟多走超过 5s 时，整轮报 UNKNOWN 并附原失败，不计 FAIL 也不计 PASS；同一格子里另有不跨休眠的失败时先报那条失败。
- 故障中带 key 的 `/audit` 只得到 12s 内的 503 或 504（504 包括 `task_commit_unknown`、`PartiallyAdmitted` 与 handler timeout）。
- 按原 key 重发后，`GET /audit/{key}` 里 `ledger` 与 `archive` 两个 durable 订阅者各恰好 1 行；任一超过 1 即同一投递被接纳两次，判失败。核对的 key 数以 `audit_keys` 报告。

## C5 慢盘

C5 慢盘由 `cargo xtask slow-disk` 运行。对象是 N=1 与 N=3 的 full-backend 进程，共用的 SQLite Task 库放在本轮新建的 256 MiB ext4 镜像上，镜像 loop 挂载到临时目录；进程日志与镜像文件不在这个卷上。`tasks.admission_timeout` 设为 1s，租期 3s。命令只在 Linux 主机上以 root 运行，需要 `mkfs.ext4`、`mount`、`mountpoint`、`fsfreeze` 与 `umount`；macOS、非 root 或缺少工具时输出 `UNKNOWN` 并写明缺什么，不输出 PASS。冻结前用 `mountpoint` 确认目标是本轮新挂的挂载点；场景中途失败时先解冻再结束进程，卷在结束时卸载；命令被强行中断时需要手动对该挂载点执行 `fsfreeze -u`。tmpfs 不支持 fsfreeze（内核 7.0.14 上返回 `Operation not supported`），场景不依赖它。每种进程数做 3 轮冻结，每轮至少 4s，期间每个进程并行探测两轮，全部探测结束后才解冻。判定如下：

- 冻结期间每次提交在 3s 内（admission 期限 1s 加余量）以 503 或带 TaskId 的 504 `task_commit_unknown` 结束。返回 200 说明写入没有被冻结，场景无效，判失败。
- 冻结期间每个进程的 `/healthz` 为 200，`kxed_fabric_live_nodes` 等于 N，慢盘不让 Fabric 误判 peer 死亡；进程全部存活。
- 解冻后不重启进程，每个进程 30s 内重新接纳提交，接纳的 Task 全部成功；之后成员数仍收敛到 N。
- 504 按 C4 的同键对账判据处理。
- 冻结期间返回 503 的键，解冻后换一个 sleep 时长用同键重提，必须被接纳。返回 409 说明调用方已经放弃的积压写入在解冻后仍然落盘（group commit 积压）。

C5 只覆盖 Task 存储。Livecell 在慢盘下的路径（慢页锁下的 detached 请求堆积、写入中取消的上传交给 `on_discard`、handler 期间常驻的上传 body）不经过这个卷，只有单元与集成测试，没有可重跑的真实进程入口。多进程各用自己的 SQLite 文件、叠加 SIGSTOP 与 SIGKILL 的历史测量见 [`2026-09-29-slow-disk-local.md`](verification/2026-09-29-slow-disk-local.md)。macOS 上可在 OrbStack 的 `--privileged` 容器里以 root 运行，VM 提供 loop 设备与 fsfreeze，运行方式与结果见 [`2026-10-04-65070a3a-linux.md`](verification/2026-10-04-65070a3a-linux.md)。

## C5b 磁盘写满

C5b 磁盘写满由 `cargo xtask disk-full` 运行，与 C5 慢盘互补：C5 的 fsfreeze 让写入阻塞，C5b 写满数据卷。写满后分两种形态：SQLite、PostgreSQL、关闭 binlog 的 MySQL、Redis 与 Valkey 的写入立即返回错误；开 binlog 的 MySQL 与 TiDB 让写入等空间，由 admission 期限截断。对象是单个 `KXED_ENV=testing` 的 full-backend 进程，`tasks.admission_timeout` 设为 5s，业务库保持缺省的内存 SQLite。不带参数时依次跑全部后端，带后端名（`sqlite`、`pg`、`mysql`、`mysql-binlog`、`tidb`、`redis`、`valkey`）时只跑这一个；立即报错的后端连同起停容器在本机约 2 到 9 秒，`mysql-binlog` 约 70 秒，`tidb` 约 130 秒。Task 存储所在的卷按后端区分：

- `sqlite`：放在 16 MiB 专用卷上的 SQLite 文件。Linux 挂 tmpfs，需要 root 或免密码 `sudo`；macOS 建 RAM disk，不需要 root。卷在结束或失败时卸载，不碰其他挂载点。
- `pg`、`mysql`、`mysql-binlog`、`redis`、`valkey`：与 [C4](#c4-数据源断连与恢复) 同一种 `kxed-c4-` 专用容器，数据目录挂在限容量 tmpfs 上（PostgreSQL 128 MiB，MySQL 512 MiB，Redis 与 Valkey 16 MiB），填满与释放都在容器里以 root 执行，主机不需要 root。容器在结束或失败时连同 tmpfs 删除。
- `mysql` 关闭 binlog，InnoDB 扩表失败立即返回「The table is full」。`mysql-binlog` 保留缺省的 binlog：binlog 写不进时提交线程等空间、每 60s 重试一次，提交阻塞而不是报错。
- Redis 与 Valkey 容器用 `appendfsync everysec` 并关闭 RDB：`always` 下 AOF 写失败时服务器直接退出，等同 C4 的停机；`everysec` 下服务器对写命令回 `MISCONF`，空间释放后自行恢复写入。
- `tidb`：PD、TiKV 与 TiDB 三个 `kxed-c4-` 容器共用 PD 的网络命名空间，只有 TiKV 的数据目录挂 512 MiB tmpfs，`storage.reserve-space` 设为 32 MiB。卷只填到剩余空间低于 `reserve-space`，TiKV 的磁盘保护随后拒绝写入，TiDB 按退避重试约 80s 才向客户端报 TiKV 磁盘已满；填到零字节时 raft engine 写不进而 TiKV 退出，那是停机，不是写满。单进程 TiDB（unistore）启动时预分配约 256 MiB 的 value log，卷满后小写入仍成功，所以写满只在 TiKV 拓扑上做。

判定如下：

- 基线 Task 成功，结果等于提交的毫秒数。
- 用 1 MiB、4 KiB、1 字节递减写入填满卷，最后一字节也返回 ENOSPC（`tidb` 按上面填到 `reserve-space` 以下）。之后至少 3 次提交失败，失败是 503，或语句已发出后失败时带 TaskId 的 504 `task_commit_unknown`。立即报错的后端在 30s 内达到 3 次，每次耗时不超过 2s，远小于 5s 的 admission 期限，阻塞写入造成的超时不会被算作立即报错；阻塞形态在 120s 内达到 3 次，每次耗时不超过 admission 期限加 3s。已有 WAL、数据页里的空闲空间、Redis 已缓冲的 AOF 与 TiKV 下一轮磁盘检查之前的空间会吸收前若干次提交（本机 MySQL 30 次、PostgreSQL 13 次，TiDB 约 500 次、约 55s），所以按次数而不是按第一次判定。
- 写满期间进程存活，`/healthz` 与 `/readyz` 仍为 200：运行期存储错误折叠为 `Unavailable`，不改变 readiness，见 [`STORAGE.md`](../capabilities/task/STORAGE.md)。`kxed_task_storage_error_total` 与 `kxed_task_reject_total{reason="storage"}` 之和大于写满前，与 `KxedTaskStorageFailing` 同口径。
- 恢复检查完成后，进程日志里有 `Task storage backend call failed`。full-backend 默认以 warn 级别经有界非阻塞写入器输出到 stdout，告警手册依赖这条日志；日志里带错误分类 `kind` 与 `code`，分类不作为判据。
- 删除填充文件后不重启进程，提交恢复为 200（立即报错的后端 20s 内，阻塞形态 90s 内：MySQL 下一次重试 binlog 写入最长等 60s，TiKV 解除拒写后 TiDB 还在退避，本机两者都约 45s），新 Task 成功且结果正确；写满期间的 504 按 C4 的同键对账判据处理。`/readyz` 仍为 200，进程用 SIGTERM 在 20s 内以 0 退出。

C5b 只覆盖单进程；多进程共享同盘见 C5。在写满的 PostgreSQL 上手工执行 `CHECKPOINT` 时，checkpointer 写不进 `pg_logical` 下的文件而 PANIC，服务器做一次崩溃恢复、断开全部连接；场景期间不触发 checkpoint，不经过这条路径。

## C6 全能力混合负载

C6 全能力混合负载由 `cargo xtask mixed-cluster` 运行，对象与 C2 相同：真实 full-backend 进程，共用一个 SQLite Task 库，业务库 `database.url` 指向同一个文件，durable 订阅写下的账本因此跨进程可查，冻结时避开写锁也只需看这一个文件。进程环境把按 IP 限流放宽到 20000/s，因为全部负载来自 127.0.0.1 一个限流键；`server.websocket.read_idle_timeout` 设为 5s，服务端每 1.25s 发一次 Ping。每类负载两个线程，按轮转投递到存活进程：

- 持久 `SleepTask` 提交，时长 20ms 到 79ms，每次请求后停 20ms。
- `AuditEvent` 发射，每次带唯一的 action 与 `Idempotency-Key`，每次请求后停 100ms，让检查点逐条对账有界。
- 交替 push 到各进程探测 uid 与广播 `lobby`，每次请求后停 20ms。

同时有每秒一次的 Cron 和 C2 的房间计分窗口，房间数为 3 × N。基线检查之后、进程故障之前，外部 `sqlite3` 进程在共享库上开 IMMEDIATE 事务持写锁 4s，长于 full-backend 的 admission 期限（2s）、短于 SQLite 的 busy 期限（sqlx 缺省 5s）：持锁后每个进程 group commit 的第一批写入已开始等写锁，admission 期限到期时返回 504 `task_commit_unknown`，释放后照常提交；之后入队的写入到期时仍在排队，返回 503 `task_storage_busy`。Task 领取每 50ms 轮询一次，第一批常常只有领取，所以持锁期间另有 6 个线程不停发射，让第一批里出现发射的接纳。一次持锁后两种结局还没有各出现一次就再持一次，最多 5 次，仍不齐判失败；齐了之后等 6s，让持锁期间到期的 Cron occurrence 补发完，再进检查点的 Cron 计数窗口；随后的检查里按原键重发的与 503 的发射各至少一条。场景需要 PATH 上的 `sqlite3`。N=1 依次对唯一进程做 SIGSTOP 6s 和 SIGKILL 后同端口重启。N=3 对每个进程依次做两种故障：SIGSTOP 至少 6s（冻结时机同 C2，避开共享 SQLite 文件的写锁），期间房间在存活进程上接管并落账；SIGKILL 后先在存活进程上落账，再同端口重启。进程在发信号前移出负载的投递列表，恢复收敛后加回。

每次 SIGSTOP 之前，在被冻结的进程上建两条绑定不同 uid 的 WebSocket，之后都不再读；冻结生效后其中一条发一帧文本，留在服务端内核的接收缓冲里，另一条什么都不发。冻结比读空闲期限长 1s 以上，SIGCONT 后立即判定：

- 没发帧的连接在 2 × `read_idle_timeout` 内被服务端结束，期限到期后读泵还要复查 100ms 才判空闲，所以在 SIGCONT 后约 100ms 关闭；该进程的 `kxed_connection_read_timeout_total{protocol="websocket",reason="read_idle"}` 增加。冻结时长按读空闲计，恢复时期限已过。harness 先轮询这个计数、确认增长后才读这条连接，否则读 socket 会回应恢复后补发的 Ping；计数增长与读到这条连接结束共用从 SIGCONT 起算的同一个 2 × `read_idle_timeout` 期限。计数是进程累计、每条连接至多计一次，冻结窗口内该进程上只有这两条 WebSocket，所以 push 送达后再要求计数恰好比冻结前多 1：多出的一次只能来自没发帧的连接，发过帧的连接若也按读空闲关闭就判失败。
- 冻结期间发过帧的连接保持打开，经同一进程 push 到它的 uid 在 30s 内送达。冻结期间到达的帧让计时重新开始：Linux 上 SIGCONT 后第一次 `epoll_wait` 返回 EINTR，tokio driver 这一轮先处理已过期的计时器，读期限到期后的复查让 socket 的就绪事件先被取到。

结论：冻结跨过读空闲期限时，连接保留的条件是冻结期间或 SIGCONT 后 100ms 复查内对端有入站帧（含 Pong）。服务端恢复时立即补发一个 Ping，持续读 socket 的客户端回的 Pong 落在复查内，连接保留；既不发帧也不读的连接在恢复后约 100ms 关闭。服务端冻结期间没有发 Ping，对端的沉默不是对端失联的证据。

基线与每次故障恢复后检查以下各项：

- 负载只出现 200、503、连接失败、Task 提交的 504 `task_commit_unknown` 与 Event 发射的 504 `task_commit_unknown` 或 `event_partially_admitted`。push 目标当时没有连接时 `ctx.push` 返回 `Ok(false)`，full-backend 的 `/push/{uid}` 把它转成 404 `no_route`，计为离线；候选进程被冻结、收敛期等不到确认时返回 504 `push_unconfirmed`（`PushError::Unconfirmed`，帧可能已送达），计为确认未知。
- Task 提交带唯一 `Idempotency-Key`，收到 504 的提交在收敛后按 C4 的同键对账判据处理，重提接纳的 Task 与其他接纳的 Task 一起检查。
- Event 发射按结局对账：返回 200 的 action，与收到 504 或没有拿到应答、在收敛后按原键原内容重发到 200 的 action，在账本里 `ledger` 与 `archive` 两个 durable 订阅者各恰好一行，任何时刻超过一行即重复投递；返回 503 的 action 两个订阅者都没有行。60s 内落定。写锁窗口之后的这次检查里两条判据都必须走到：按原键重发的与返回 503 的 action 各至少一条。
- 暂停 Event 负载并等在途发射结束，各存活进程的 `full_backend_audit_every_process_total{source="request"}` 相隔 500ms 两次读数相同后作基线，经一个进程发射 5 次：每个存活进程的计数恰好各涨 5，再过 1s 不再变化。full-backend 的 Cron 心跳每 30s 在应用内发一条 `AuditEvent`，场景暂停不了它，它的 `every_process` 执行记在 `source="cron"`，不进这条判据。
- 每个进程上新建 WebSocket，经另一进程 push 到它的 uid，30s 内送达。
- 每个进程 TCP 与 UDP 回显正确。
- 全集群 Cron 在 6s 内触发 3 到 8 次，即只由一个进程触发，且没有停摆。
- 上一窗口接纳的每个 Task 在共享库里终止于 `succeeded`，60s 内完成，不得出现 `lost` 或其他终态。
- 房间判据同 C2：同一激活内每分恰好落账一次，N=1 重启后全部房间换激活。
- 结束时所有进程日志没有 panic。

## T-DS Task 数据源分区

`./target/release/kxed-task-orchestrator --datasource-partition`（T-DS）只运行 docker 放置，需要 `KXED_BENCH_DOCKER_NETFILTER_IMAGE`。`KXED_BENCH_TASK_DATABASE_URL` 的主机必须是 IPv4 字面量，因为规则按 IP 匹配；数据源容器要接在 `KXED_BENCH_DOCKER_NETWORK` 上，并分到固定 IP。三个 App 把 `tasks.storage.lease_duration` 设为 3s。进程 2 提交 8 个 handler，每个持有执行槽 6s，然后向同一数据源的外部账本追加一行；再提交 8 个只持有 1.5s、不写账本就返回的 handler，它们在切断生效之后、本机租约失效之前返回，终态提交在切断期间发出。账本是 SQL 表 `kxed_bench_task_ledger`，在 Redis/Valkey 上是列表键 `kxed-bench-ledger:{namespace}`，不按键去重。进程 2 开始执行后，控制进程在它的网络命名空间里双向丢弃到数据源端口的 TCP 包；Fabric 保持连通。等其余进程读到全部终态后恢复，此时切断已超过三个租期。判据如下：

1. 进程 2 在切断时至少持有一个在跑的 handler。
2. 每个被接管的 TaskId，旧 handler 的撤销时刻都早于新 handler 的开始时刻，时刻由各进程按同一内核时钟记录。
3. 旧 handler 在切断后没有走到副作用，恢复后也没有任何活动。
4. 每个 TaskId 恰好一行账本，写入方的 pid 与 attempt 等于终态里的值，被接管任务的账本行晚于旧 handler 撤销。
5. 进程 2 的 `kxed_task_storage_error_total{operation="renew"}` 大于 0，证明切断确实落到了它的 Task 存储。
6. 恢复后进程 2 不重启，再提交并读回 32 个 Task；过一个租期后重读终态，结果不变，迟到的续租、检查点与结算没有改写结果。
7. Fabric 重新汇合。
8. 不写账本的那批里，凡是切断期间在进程 2 上返回的 Task，终态都来自接管方（另一个 pid、更大的 attempt），恢复后进程 2 上不再有它们的活动。至少有一个这样的 Task 是场景前提，与第 1 条同类，不成立时判 harness 失败，不是框架判据。切断期间发出的终态提交在恢复后是否送达存储，客户端看不到，这一条只以终态作证据，送达由第 9 条在服务器侧核对。
9. Redis 与 Valkey 上，第 8 条那批 Task 里进程 2 在切断期间写进连接的 `finish` 脚本调用，必须在恢复后 40s 内出现在控制进程对数据源开的 `MONITOR` 里，来源是进程 2 的地址。旧租约由程序判定：同一 Task 必须已有另一个客户端发出的 `finish` 先到达服务器，它带的租约（id、incarnation、owner、generation）与迟到的那条不同。之后重读的终态与恢复前相同，即租约条件挡下了这次迟到的结算。没有看到送达判 harness 失败。

第 9 条的构造前提是让写进连接的命令活过切断：Linux 上 Fred 连接的 `TCP_USER_TIMEOUT` 取 `tasks.storage.connect_timeout`，默认 5s 短于约 9s 的切断，内核会中止连接、丢掉未确认的数据，所以 Redis 与 Valkey 上进程 2 的 `connect_timeout` 设为 30s，其余进程保持默认。代价是 Redis 与 Valkey 上的 T-DS 不再覆盖进程 2 用默认期限时连接被中止、迟到结算随之丢弃的路径；这条路径在默认配置下由更早的运行覆盖，见[第 49 轮 R 段记录](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)。

SQL 后端的终态提交是事务，BEGIN 往返之后才发 UPDATE，切断期间的结算停在开事务处，调用方放弃后 UPDATE 不再发出；[第 49 轮 R 段记录](verification/2026-10-14-d74d980b-r49-wave-r.md#复跑结果)在 PostgreSQL 上开 `log_statement = 'mod'` 核对过恢复后没有这样的 UPDATE 送达，第 9 条只在 Redis 与 Valkey 上判定。

通过时输出 `TASK_DATASOURCE_PARTITION PASS`，`TASK_DATASOURCE_PARTITION {...}` 行记录切断生效耗时、撤销滞后与最小接管间隔，Redis 与 Valkey 上另记送达的迟到结算数（`late_finish_deliveries`）与第一条送达的命令。PostgreSQL、MySQL、TiDB、Redis 与 Valkey 各运行一次。`cargo xtask reliability --only task-partition` 依次运行 `--partition` 与 `--datasource-partition`。

## D-F dispatch 执行进程故障

`./target/release/kxed-dispatch-orchestrator --faults`（D-F）在本机起两个真实 App 进程，组成一个 Fabric 集群：进程 0 是唯一的执行进程，进程 1 设 `tasks.execution.enabled = false`，只发起调用。两个进程的 `dispatch.timeout` 都是 3s。SIGKILL 与 SIGSTOP 各起一个新集群运行一轮：

1. 进程 1 先发一次立即返回的调用，结果必须来自进程 0。
2. 进程 1 在后台发起 8 次调用，函数体进入后一直不返回；进程 0 报告 8 次全部开始执行后，控制进程向它发信号。
3. 8 次调用都必须以 `dispatch_interrupted` 或 `dispatch_timeout` 结束，分类是 `Indeterminate`，从发起到返回不超过 `dispatch.timeout` 加 1s。调用已经进入函数体，返回 `NotExecuted` 或 `Settled` 都判 FAIL，分类含义见 [Result dispatch 的错误与分类](guide/11-dispatch.md#错误与分类)。
4. SIGKILL：之后的调用在 30s 内收敛到 `NotExecuted`（`dispatch_no_executor` 或 `dispatch_unavailable`），其间任何一次成功都判 FAIL；被杀进程以信号结束，进程 1 正常停机。
5. SIGSTOP：冻结期间再发一次调用，必须在期限内以错误返回，且不是 `Settled`；SIGCONT 之后的调用在 30s 内回到进程 0 执行成功，两个进程都正常停机。
6. 第 3 至 5 条的每一次调用都在 `dispatch.timeout` 加 1s 内返回。

每轮输出一行 `DISPATCH_FAULT {...}`，记录在途调用的错误码分布、返回耗时、冻结期间的探测结局与收敛所用的调用次数；两轮通过时输出 `DISPATCH_FAULTS PASS`。场景只用本机放置，不需要 docker 与 root。

## 停机、滚动发布与新旧版本混跑

`shutdown-load` 的滚动替换代表的是进程侧合同：endpoint 先于 SIGTERM 摘除时，被替换进程把已接纳的请求与 Task 收尾后以 0 退出，替换进程在剩余两个副本保持 quorum 的前提下加入，客户端看不到失败。它不代表真实 Kubernetes 集群：负载均衡池是 xtask 进程内的列表，摘除同步生效，没有 kube-proxy、Ingress 或 Gateway 的传播延迟，因此 preStop 从 5 s 缩到 1 s；没有 kubelet、探针周期、调度、镜像拉取与 Pod IP 变化；替换进程沿用旧进程的端口与共享 SQLite 文件。部署资产本身的静态约束由 `kustomize-contract` 负责。

`k8s-rolling` 补上真实 Kubernetes 的一段：Deployment controller 的替换顺序、kubelet 执行 preStop 后再发 SIGTERM、宽限期计时、readiness 探针把新 Pod 加入 EndpointSlice、kube-proxy 按 EndpointSlice 更新 NodePort 转发，以及新 Pod 换了 Pod IP 后经 DNS seed 重新组成 quorum。它只代表单节点 kind 上的 NodePort 路径：没有 Ingress、Gateway 或云负载均衡器的摘除传播，没有跨节点调度、镜像拉取与节点故障，负载强度低于限流上限，image 是本机构建而不是 digest 固定的 release。云集群的入口传播仍以该环境自己的滚动发布观测为准。

`upgrade-mix` 的每个稳定状态都要满足：替换前提交的 2 s Task 与新提交的 Task 全部 `succeeded`；504 `task_commit_unknown` 按原键重提只落一个；业务账本里 Cron 每个 occurrence 只有一个 TaskId，occurrence 数逐阶段增长（6 s 内触发 3 到 8 次只作辅助）；替换前与稳定状态发出的带 key `POST /audit` 按原 key 重发后，`ledger` 与 `archive` 两个 durable 订阅者各恰好一行；三个房间计分收下且 fence 不回退；停机容器退出码 0；所有日志没有 `panicked`，也没有 `task storage record format is unsupported or corrupt`；信封格式相同时还不能有 `durable Task record uses another envelope format`。信封格式不同的整批替换里，停机前一刻 Cron 刚写下、还没执行的基线格式记录，HEAD 读得懂（基线是前一个格式）时照常执行，读不懂时认出并留着，这条日志不判 FAIL。

`upgrade-mix` 只覆盖 SQLite 后端。基线 revision 早于 `6968fd8d`、没有业务账本路由时，Cron occurrence 与 durable 投递两项只在全部承接进程都是 HEAD 的阶段核对。

两个 revision 的 `HELLO_VERSION` 相同时，full-backend 之后再跑 fly-tenant 一段：三个 fly-tenant 容器共用同一 volume 里的 SQLite 业务库（账户、cookie session、认证记录与订单），image 都按 HEAD 的 `examples/fly-tenant/Dockerfile` 构建。逐台换成 HEAD 时，替换前登录的 cookie 在每个新进程上仍能读到订单列表，新账户能在新进程上登录，经 Livecell 保存的订单跨新旧进程各只一行。

现有 revision 里没有 `HELLO_VERSION` 相同而 `LC_VERSION` 不同的一对，fly-tenant 一段因此另构建一个 HEAD 检出里把 `LC_VERSION` 加一的 image，代表下一个只抬升 Livecell 转发版本的发布。把节点 2 换成它之后，同一 cookie 在三台上取首屏：同版本的两台结论相同，另一版本相反，一边 200、一边 503，即跨版本的转发被拒；节点会话建立之前的 503 按 Retry-After 在 60 s 内重取。其余两台随后整批替换，替换前挂起的旧 page 拿到重挂信号，带表单快照重挂后保存只落一行，cookie 依旧有效。`HELLO_VERSION` 不同时新旧进程组不成集群，这一段不运行。
