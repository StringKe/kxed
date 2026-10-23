# Prometheus 监控

告警规则分四个标准 Prometheus rule file，放在同一 `rule_files` 列表里。四个文件必须一起加载，任一个缺失都会让对应的故障面没有告警。

| 文件 | 告警数 | 覆盖的告警 |
|---|---|---|
| [`prometheus-rules.yaml`](prometheus-rules.yaml) | 三十二条 | scrape target 丢失、target 全部消失、Watchdog 心跳、readiness、Task 存储错误、Task 存储变慢、成员下降、full-mesh session 不一致、节点上限超限、放置探针静默、静默 session 被回收、mesh dial 失败、seed 解析失败、Busy 比、inbound drop、user convergence 扇出、业务 task panic、Livecell 转发失败率、foreign settle、gossip 认证拒绝、Fabric 握手认证拒绝、quorum 欠配、放置面不可用、放置面 degraded、放置面从未 primed、fence 时钟回拨、Resident 调用重试比、接管握手背压比、Resident tick 失败比、Event payload 解码拒绝、HTTP session 持续容量淘汰与 session record 超限 |
| [`prometheus-overload.yaml`](prometheus-overload.yaml) | 二十七条持续限载、饱和、回调超时与卡住、依赖存储故障告警 | admission 拒绝、UDP handler 满、Presence admission 拒绝、listener 本端错误、Resident 邮箱拒绝、Resident deactivate 被强制取消、Resident 回调超时比、Resident tick 卡住、Event handler 卡住、runtime tick 停顿、限流拒绝、Fly 登录额度满额、auth 账户表登录额度满额、共享限流后端失败、数据库连接池占满、数据库归还检查失败、数据库连接池接近上限、数据库语句变慢、search 同步滞后、search 同步 relay 停滞、search 积压统计停滞、search dead letter、认证与 session 存储持续失败、Livecell 有界资源拒绝、Livecell 上传失败比、Livecell 上传删除失败和 Livecell 上传存储按进程分裂 |
| [`prometheus-service.yaml`](prometheus-service.yaml)（group `kxed-service`） | 十七条服务质量、版本、配置与进程内数据告警 | HTTP 5xx 比例两档、客户端放弃请求比例、plugin 未就绪、Fabric HELLO 版本不符、集群一致键与对端不同、topic 部分投递、同一 job 多 revision 并存、wire 形状不符、Task 存储只在本进程、session store 只在本进程、cache 只在本进程、限流按进程计数、Task 记录不可读被结算、Task 记录的信封格式读不懂、Task 存储时钟跳变和进程日志丢行 |
| [`prometheus-delivery.yaml`](prometheus-delivery.yaml)（group `kxed-delivery`） | 九条投递缺失与投递延迟告警 | 普通 emit 跳过 durable 订阅者、没有声明认领的未结束 Task 记录、SSE 慢订阅者持续丢帧、停机时流式 gRPC 被取消、启动对账取消了 `App::cron` 计划、`App::cron` 对账失败、Task 或 durable Event 投递进入死信、Task 队列等待过长、进程内待执行队列持续增长 |

`tests/deploy/static.sh` 使用本机 `promtool` 或 `KXED_DEPLOY_DOCKER=1` 下固定 digest 的 Prometheus 3.14.0 `promtool` 验证。安装前还要使用与生产 Prometheus 相同版本验证并加载：

```bash
promtool check rules deploy/observability/prometheus-rules.yaml \
  deploy/observability/prometheus-overload.yaml \
  deploy/observability/prometheus-service.yaml \
  deploy/observability/prometheus-delivery.yaml
promtool test rules deploy/observability/prometheus-*.test.yaml
```

单测按告警面分成十二个文件：

| 文件 | 覆盖 |
|---|---|
| [`prometheus-rules.test.yaml`](prometheus-rules.test.yaml) | readiness、Task 存储错误、mesh 认证与 seed、quorum 欠配与 Livecell 转发 |
| [`prometheus-fabric.test.yaml`](prometheus-fabric.test.yaml) | 成员下降、full-mesh session 不一致、Busy 比与 inbound drop |
| [`prometheus-service.test.yaml`](prometheus-service.test.yaml) | `kxed-service` 组的全部十六条 |
| [`prometheus-delivery.test.yaml`](prometheus-delivery.test.yaml) | `kxed-delivery` 组的全部九条 |
| [`prometheus-overload.test.yaml`](prometheus-overload.test.yaml) | admission、UDP、Resident 邮箱、限流、连接池、search 同步滞后与 relay 停滞、dead letter、认证与 session 存储和 Livecell 有界资源拒绝 |
| [`prometheus-handler.test.yaml`](prometheus-handler.test.yaml) | Resident deactivate 强制取消、Resident 回调超时比、tick 与 Event handler 卡住和 runtime tick 停顿 |
| [`prometheus-dependency.test.yaml`](prometheus-dependency.test.yaml) | 数据库归还检查、search 积压统计停滞、Livecell 上传失败与上传存储按进程分裂、共享限流后端、Fly 与 auth 账户表的登录额度满额、Presence admission 与 listener 错误 |
| [`prometheus-database.test.yaml`](prometheus-database.test.yaml) | 数据库连接池接近上限与语句变慢 |
| [`prometheus-storage.test.yaml`](prometheus-storage.test.yaml) | Task 存储变慢 |
| [`prometheus-placement.test.yaml`](prometheus-placement.test.yaml) | 放置面、Resident 与 Event |
| [`prometheus-session.test.yaml`](prometheus-session.test.yaml) | HTTP session |
| [`prometheus-availability.test.yaml`](prometheus-availability.test.yaml) | target 丢失与 Watchdog |

每条比例或持续时间判据都配一条常态负向断言，证明它在正常收敛与正常升级窗口里保持静默。测试格式依据 [Prometheus 规则测试文档](https://prometheus.io/docs/prometheus/latest/configuration/unit_testing_rules/)。

EC2 上由主机 Prometheus agent 或受控 sidecar 抓取 loopback metrics：全部 preset 的运维面都在 `server.management.bind`，抓取 `http://127.0.0.1:9090/metrics`；业务端口对 `/healthz`、`/readyz` 与 `/metrics` 返回 404。9090 与 Prometheus 默认的 web 监听端口相同，同机运行的 agent 须以 `--web.listen-address` 改用其他端口。NGINX 和 Caddy 的公网入口对 `/metrics` 返回 404。

Kubernetes workload 为每个 Pod 声明 `prometheus.io/scrape=true` 和 `prometheus.io/path=/metrics`；全部 overlay 都把运维面放在独立端口，`prometheus.io/port` 是 `9090`。Prometheus 的 Pod discovery 必须按这些注解保留 target，不能只抓 `kxed-http` Service，因为 split preset 的该 Service 只选择 public Pod，而 background Pod 也有 Task、Cron 和 Fabric 指标。Gateway API 和 Ingress 的公网 route 不匹配 `/metrics`；抓取器从集群内直接访问 Pod。

抓取结果必须保留 `namespace`、`pod` 和 `app.kubernetes.io/component` 标签，并把唯一 Pod 名纳入 `instance`。Prometheus 是否自动解释注解取决于安装方式；没有 annotation discovery 的发行版必须在现有 scrape configuration 或 PodMonitor 中显式实现同一筛选和端口路径，不能假定注解本身会启动抓取。

Prometheus 必须为每个 scrape target 保留唯一 `instance`，并让同一部署共享 `job`。`KxedFabricBusyRatioHigh` 按 `job` 聚合；Task 存储告警只合并同一 target 的 `operation`，保留其他抓取标签。计划内缩容会满足 live-node decline 表达式，发布系统必须在 drain 窗口 silence `KxedFabricLiveNodesDeclined`，但不能 silence readiness、drop 或 panic。

`kxed-availability` 组的三条规则不依赖 kxed 指标本身：`KxedTargetDown`（`up{job="kxed"} == 0` 持续 1m）与 `KxedTargetAbsent`（`absent(up{job="kxed"})` 持续 5m）要求 scrape job 名为 `kxed`，job 名不同时替换这两条规则里的 `job="kxed"`。卡死的进程不再应答抓取，失败抓取会立即让它的 `kxed_*` 序列过期，其余规则都不成立，N=1 也没有对端发现它；这两条是这种状态下唯一的告警。`Watchdog` 永远成立，Alertmanager 必须把它单独路由到外部 dead-man's-switch 接收方，接收方在一个 `repeat_interval` 内收不到它就说明 Prometheus、Alertmanager 或它们之间的网络已经不能送出告警：

```yaml
route:
  routes:
    - matchers: [alertname="Watchdog"]
      receiver: heartbeat
      group_wait: 0s
      repeat_interval: 1m
receivers:
  - name: heartbeat
    webhook_configs:
      - url: https://heartbeat.example.com/kxed   # 换成外部心跳服务的地址
        send_resolved: false
```

`Watchdog` 不能被 silence 或 inhibit，也不能路由到普通值班接收方。EC2 主机上的进程卡死由 [`kxed-liveness.timer`](../ec2/README.md) 自动重启，`KxedTargetDown` 覆盖重启失败或主机整体不可达。

告警处理顺序：

0. `KxedTargetDown` 或 `KxedTargetAbsent`：前者看进程状态、loopback 或 Pod 的 metrics 端口与 `journalctl` 或 Pod 日志，卡死的进程需要重启；后者看 scrape 配置、服务发现与 job 名。
1. `KxedNotReady`：确认入口已摘除实例，再按 `kxed_plugin_ready` 分流。节点上限不进入 readiness，超限时这条不会成立。
    1. 有 plugin 的 `kxed_plugin_ready{name}` 为 0（同时成立 `KxedPluginNotReady`）：`redis` 或 `seaorm` 是依赖探测连续失败 `redis.health_check_failure_threshold` 或 `database.health_check_failure_threshold` 次，查对应 Redis 或数据库的可达性、凭据与延迟，存储恢复后探测转绿、readiness 自动恢复；其他 plugin 读它自己的日志。
    2. 全部 plugin 都为 1 而 `kxed_ready` 为 0：读 `/readyz`（配了 `server.management.bind` 时在运维端口）的 503 正文，首行 `not ready`，其后每行 `reason: <原因>`，原因是 `starting`、`draining`、`fabric not accepting`、`plugin <name>`、`placement degraded`、`runtime task failed` 或 `transport task exited`。`runtime task failed` 与 `transport task exited` 查进程日志里的 task failure 与退出状态，`fabric not accepting` 与 `placement degraded` 按第 2、12 条查放置面。
2. `KxedFabricSessionMismatch` 或 `KxedFabricLiveNodesDeclined`：检查 `KXED__FABRIC__CLUSTER__ADVERTISE`、`KXED__FABRIC__GOSSIP__ADVERTISE`、seed DNS、Security Group 和 NetworkPolicy。`KxedFabricSeedResolveFailed` 表示 seed 连续 10 分钟解析失败、超时或解析为空，孤立进程停在 1 个活节点、`/readyz` 返回 503，这时上面两条都不会成立；进程日志的 `fabric seed resolution failed` 写明 seed 与 resolver 错误，检查 `fabric.seeds`、headless Service 名与集群 DNS。
3. `KxedFabricOverCapacity`：活节点超过 32，allowed projection 被截断，HRW 结果不再跨进程一致。放置面已 fail-closed，连接面仍在服务，因此 readiness 与业务 5xx 都看不到它。把集群缩回 32 个进程以内。
4. `KxedPlacementPeerSilent`、`KxedFabricSilentSessionReaped` 或 `KxedFabricDialFailed`：gossip 认为存活的 peer 在 TCP 面不可达。第一条是 3 秒以上收不到它的放置探针，在被 quorum 个成员报告静默满 15 秒之前它仍在 HRW 候选集里，名下实体从本进程不可用，而本进程放置面不 degraded，之后 `kxed_fabric_placement_excluded_peers` 上升、实体迁到其余成员；第二条是已建立的 session 停止应答放置探针后被拆掉，第三条是重新 dial 失败。先在整个 job 上查哪个实例的 `kxed_fabric_mesh_tick_stall_total` 在增长（该实例同时成立 `KxedFabricMeshTickStalled`）：计数记在 runtime 停顿过的进程自己身上，被报成 silent 的正是它，对端的报告与回收是正确反应，按第 36 条查它的 CPU 与阻塞代码，不是链路故障。计数没有增长时再检查中间设备的空闲超时、NAT 表、Fabric cluster 端口的 Security Group 与 NetworkPolicy，以及 PSK 一致性。
5. `KxedFabricBusyRatioHigh` 或 `KxedFabricInboundDropped`：检查 `kxed_task_ready_items`、`kxed_fabric_credit`、连接 fan-out 和 workload 放大；业务按 at-most-once 合同执行补偿。
6. `KxedFabricUserConvergenceFanoutRatioHigh`：超过一成的 `Dest::User` 投递找不到 canonical Presence route，这部分推送从 1 帧放大成 N-1 帧。少量占比是 bind 到 Presence Put 的正常传播窗口；越过阈值说明成员离开或换代后的 Presence 对账没有收敛。先看 `kxed_presence_sync_failing_peers` 与按 reason 分的 `kxed_presence_sync_failure_total`：某个对端的快照同步转入失败时记一条 warn，恢复时记一条 info；`reason="incomplete"` 表示对端拒收了缺 Entry 或已过期的一轮快照，owner 下一个 tick 重发，不是拥塞；`reason="no_route"` 持续增长表示对端在快照开头就拒收，不会随重发自愈，对照对端的 `kxed_presence_sequence_ahead_reject_total`：它增长说明 owner 墙钟领先对端超过 24 小时，修正 NTP 或 chrony，否则查两端版本是否一致；`kxed_presence_resync_request_total` 持续增长说明本机的增量广播漏投，或本机收到的快照不完整、正在等 owner 重发，全量对账在反复进行。
7. `KxedRuntimePanicked`：覆盖 Task handler、Mapper、Reducer、Event、协议 handler、result dispatch 以及 Resident 的 activate、handle 与 deactivate；dispatch 与 Resident handle 的 panic 计在执行它的进程上。Task 的 `kxed_task_panic_total` 按 `normal|map|reduce` 标注 `phase`，告警合并同一 target 的 `phase`。按无 payload 的结构化日志定位 kind、TaskId 和声明名字，确认重试、幂等键和业务状态后再重放。
8. `KxedLivecellForwardFailing`：检查 owner 节点存活、mesh session 与 `livecell.forward` 的并发闸和限流预算。
9. `KxedFabricForeignSettled`：非本 session 登记的 Reply、Reject 或 AckBatch 被丢弃，按协议违规或伪造结算处理，定位发出方。
10. `KxedFabricGossipAuthRejected` 或 `KxedFabricAuthRejected`：最近 5 分钟收到本集群名、但用不同 `fabric.psk` 封装的 gossip datagram，或 Fabric cluster 端口的 Noise 握手因双方 PSK 不同而失败；计数停止增长 5 分钟后告警熄灭。先排除 PSK 轮换窗口，再排查 gossip 端口或 cluster 端口上的未授权进程，以及放行它们的 NetworkPolicy 与 Security Group 规则。
11. `KxedPlacementQuorumUndersized`：`fabric.placement.quorum` 不是活节点数的多数派，对称分区可产生双 owner。按实际副本数把 quorum 提到 `N/2 + 1`，同时把 `fabric.placement.expected_nodes` 写成稳态副本总数，让启动期校验拒绝少数派 quorum。判据与复位见本文末尾。
12. `KxedPlacementUnavailable` 或 `KxedPlacementDegraded`：本进程的 Resident 调用全部返回 `Unavailable`，显式内存模式的 HRW Cron 停止创建 occurrence。持久 Cron 由数据库事务协调，不依赖该放置视图。按 `reason` 标签分流：`quorum` 查 gossip 收敛、PSK 一致与副本数，`empty` 查是否还有成员同时具备 resident hosting 与 `tasks.execution`，`over_limit` 查是否超过 32 节点上限。
13. `KxedPlacementNeverPrimed`：本进程自启动以来一次租约都没刷新成功，Resident 调用全部 `Unavailable`，notify 全部按 `reason="bootstrapping"` 丢弃。Fabric 视图可能看起来是健康的，`KxedPlacementUnavailable` 不会替它成立。查放置 watch task、PSK 一致、gossip 可达，以及本进程是否同时具备 resident hosting 与 `tasks.execution`。
14. `KxedPlacementFenceSkewed`：本进程见到秒基数领先本机墙钟的 fence。来源有两个：本机墙钟回拨后自己发放的 fence，或前任在 release 应答里回报的 fence，所以偏斜的时钟可能在告警所在主机，也可能在任一前任主机。跨接管的 fence 单调前提失效，业务的 `WHERE fence <= $fence` 条件写可能拒绝新 owner，也可能接受前任的迟到写入。前任回报的 fence 领先超过 24 小时时不吸收，该前任仍可达期间每一轮接管握手都会放弃，它名下的 key 持续返回 `Unavailable`，同时 `kxed_placement_claim_total{outcome="timeout"}` 增长。查集群内所有主机的 NTP 或 chrony，并把 `kxed_placement_fence_skew_max_seconds` 与接管窗口对比。
15. `KxedResidentCallRetryRatioHigh` 或 `KxedPlacementClaimBackpressureRatioHigh`：前者是 Resident 调用平均每次超过 0.2 次框架重试，分子按重试次数计，比值可以超过 1；后者是超过一成的 release 探测应答是对端传输层背压（`Busy` 或 `Overloaded`），分母只含 `released`、`absent`、`retained`、`backpressure` 这四个逐次应答计数的结果。成员变化后的短暂上升是常态。前者持续越阈说明视图不收敛，查 gossip 收敛、quorum 与租约续约；后者持续越阈说明前任过载，查对端的 Busy 比、inbound drop 与 `kxed_fabric_credit`。降低 `residents.placement.claim_concurrency` 可以减小每个 key 的扇出，提高它只会加重对端负载。
16. `KxedResidentTickFailing`：超过 5% 的周期回调返回错误，tick 负责的周期结算没有发生。框架不重试 tick，下一个间隔照常再跑一次。查 handler 错误、它写的存储与它提交的 Task。
17. `KxedEventDecodeRejected`：滚动升级窗口之后 `kxed_event_decode_reject_total` 仍在增长，订阅者解不开收到的 Event payload，这些投递被丢弃而不错位执行。payload 按字段名编码，加字段写 `#[serde(default)]`、删字段都兼容；改字段类型或加枚举变体的构建与旧构建共存时才会解码失败。先确认滚动升级已经结束，再按业务幂等性重放受影响的操作。
18. `KxedTaskStorageFailing`：最近 2m 内的 Task 存储错误，或因存储失败被拒绝的提交（`kxed_task_reject_total{reason="storage"}`），持续满足告警条件 3m，单次已恢复的错误不会触发。磁盘写满或只读副本这类只让写入失败的故障，可能只体现为提交被拒绝。原因在 warn 日志 `Task storage backend call failed` 里，每进程每 30 秒一条：SQL 存储记 `kind` 与 `code`（SQLSTATE 或 SQLite 扩展码），Redis 与 Valkey 在 `error` 字段记驱动原文，认证失败、库不存在或只读副本这类不会自愈的原因要从这里分辨。检查数据库可用性、事务锁和连接超时，再按 `kxed_task_storage_error_total` 的 `operation` 定位领取、续租、结果提交、取消或 Cron 操作。`operation="record"` 表示某条已领取的记录无法继续执行，它每个租期重试一次，按日志中的 `task_id` 检查该记录与本次发布是否改了声明或上限；Cron 计划被跳过时日志带 `schedule_id`。存储确认未知时先查原 TaskId，避免把连接故障当成任务未执行而重复提交。
19. `KxedSessionEvictionSustained`：`SessionPlugin::new()` 的进程内 store 的已登录池连续 15 分钟都有容量淘汰，最久未访问的已登录用户在到期前掉线。匿名 session 在独立池里淘汰，计入 `kxed_session_anonymous_evict_total`，不触发这条告警。在 `session.max_record_bytes` 预算内提高 `session.memory.max_entries`、缩短 session expiry，或改用 Redis 这类共享 store。单次淘汰不告警。
20. `KxedSessionRecordRejected`：`kxed_session_record_reject_total{operation="write"}` 增长表示 handler 写入的 session record 超过 `session.max_record_bytes`，请求以 500 结束且不下发 cookie；`operation="load"` 表示 backend 按原始字节报告了超限 record，adapter 未解码就删除了它，该用户按新 session 继续，原 session 数据连同登录态一并丢失，常见于调小上限或新旧进程上限不同的滚动升级，需判断是否回滚上限。把大对象移到以 session 为 key 的服务端存储。
21. `KxedTaskStorageLatencyHigh`：某个 `operation` 的成功调用平均耗时（`kxed_task_storage_operation_seconds_total` 与 `kxed_task_storage_operation_total` 的 5m 速率比）持续 10m 超过 0.5s。阈值约取 `tasks.control_timeout`（默认 1s）的一半：成功调用的耗时被截在这个期限以内，平均值要越过 1s 只能靠失败与超时调用撑起，那时 `KxedTaskStorageFailing` 已覆盖；调大 `tasks.control_timeout` 时按同一比例调整阈值。分子含失败和被丢弃的调用，分母只含成功调用，因此全部调用都失败时分母为 0，这条告警静默，由 `KxedTaskStorageFailing` 覆盖。查数据库负载、锁等待、连接池占用、磁盘与到数据库的网络延迟。`claim`、`renew` 变慢会缩短租约剩余时间，最终表现为租约丢失与重复执行；先降低负载或扩容数据库，再检查租期与 `control_timeout` 是否留足余量。
22. `KxedHttpAdmissionSaturated`：HTTP 请求预算或 TCP、HTTP 连接 admission 连续 10 分钟拒绝（`reason="busy"`，停机时的 `closed` 不计）。对照 `kxed_http_request_admission_reject_total` 与 `kxed_connection_admission_reject_total{protocol}` 找出饱和的预算，扩容或在内存预算内调高 runtime admission 上限。
23. `KxedUdpHandlerSaturated`：在途 UDP handler 占满后持续丢弃数据报（`reason="handler_capacity"`），对照 `kxed_udp_handler_in_flight`，查慢 handler 或数据报洪泛后扩容；UDP 按 at-most-once 交付，被丢弃的数据报不会补发。`too_large` 是发送方问题，`not_accepting` 只在停机时出现，都不触发这条。
24. `KxedResidentMailboxSaturated`：Resident 邮箱持续拒绝调用（`full`、`bytes`、`closed`），调用方收到 `Busy`。按 `kxed_resident_mailbox_depth` 找热点实体，确认是否有 key 流量倾斜，按 `kxed_resident_handle_in_flight` 与 `kxed_resident_handle_seconds_total` 判断 handler 是否变慢，`closed` 持续则查实体是否反复失活或迁移。
25. `KxedSecurityRateLimitSustained`：公网限流平均每秒拒绝超过 1 次并持续 10 分钟。来源是滥用客户端时在边缘封禁，是 `security.rate_limit` 低于真实需求时调高 `requests_per_second` 与 `burst`。
26. `KxedDatabasePoolSaturated`：健康探测在业务连接池里取不到应答连接、独立探测池仍然正常，即数据库可用但池被占满。readiness 不因此转红，这条是唯一信号。查慢查询与锁等待，在服务端上限内调高连接数，或扩容；请求会先在池上排队超时再失败。
27. `KxedSearchSyncLagHigh`：某个索引最旧的未处理 outbox 行超过 5 分钟并持续 10 分钟，搜索结果缺少最近写入。看 `kxed_search_sync_relay_round_failure_total` 与 `kxed_search_sync_relay_last_success_timestamp_seconds` 判断 relay 是否停滞，再查引擎可用性与 `kxed_search_sync_pending_rows` 是否超出 relay 吞吐。lag gauge 每个 relay 至多每 5 秒刷新一次，清零后最多滞后一个间隔，不影响这条告警的 10 分钟判据。relay 轮次失败时 lag gauge 冻结在旧值，这条可能不成立，停滞由下一条覆盖；relay 轮次成功而积压统计查询持续失败时 gauge 同样冻结，由第 35 条覆盖。引擎写入越过本轮截止时轮次仍算成功、`KxedSearchSyncRelayStalled` 不成立，被放弃的 key 保持租约一个租期后才重领，表现为 `kxed_search_sync_operations_total{outcome="abandoned"}` 增长与 warn 日志 `search sync relay abandoned keys at the round deadline`；查引擎写入延迟与引擎 `timeout` 是否留足余量，持续放弃会耗尽 attempts 进入 dead letter。
28. `KxedSearchSyncRelayStalled`：relay 最近 5 分钟有失败轮次，且距最近一次成功轮次超过 5 分钟（或进程启动以来从未成功），持续 10 分钟。此时 `kxed_search_sync_lag_seconds` 停在旧值，低估积压。查 outbox 数据库的可用性与凭据，再看 relay 的 warn 日志；最近一次成功轮次之后的写入都没有进入索引。
29. `KxedSearchDeadLettered`：最近 10 分钟有同步行耗尽重试进入 `kxed_search_dead_letter`，对应文档在索引里缺失或过期。读条目里的错误，修复原因（mapping 冲突、文档过大、文档无法序列化）后重放 dead letter；凭据或授权故障不进 dead letter，看 `KxedSearchSyncLagHigh` 与引擎的 `error` 日志，见 [`SYNC.md`](../../plugins/search/SYNC.md)。
30. `KxedAuthSessionStoreFailing`（critical）：认证存储或 validator、授权 grants 来源、HTTP session backend 任一个在连续 5 分钟的每个 5 分钟窗口里都有失败，受影响的请求以带 `Retry-After` 的 503 结束，readiness 可能仍为绿。按三个指标的标签依次分流：
    1. `kxed_auth_unavailable_total` 按 `reason` 区分：`store_query`、`store_timeout`、`store_poisoned`、`store_corrupt` 指向 AuthStore，`validator_*` 指向自定义 validator，`cookie_store`、`cookie_unbound` 指向 session 侧，`session_layer_missing`、`request_context_missing` 是装配错误，`clock`、`entropy` 是主机问题。原文在 warn 日志 `authentication unavailable` 的 `reason` 与 `error` 字段；`kxed_auth_store_timeout_total{guard,source}` 中 `source="request"` 增长的 guard 就是故障 guard。
    2. `kxed_authz_decisions_total{outcome="unavailable"}` 按 `guard` 找到 grants 来源失败的 guard，原文在 warn 日志 `authorization unavailable` 的 `guard` 与 `error` 字段。
    3. `kxed_session_backend_error_total` 按 `operation`（`create`、`save`、`load`、`delete`，以及 `session_block` 取放租约的 `lease`、`release`）找出失败的 session 操作，warn 日志 `session backend call failed` 的 `kind` 区分 `backend`、`timeout`、`encode`、`decode`；`encode`、`decode` 是记录格式问题，其余是 backend 不可用。
    4. 定位到存储后，检查对应 Redis 或 SQL store 的可达性、凭据与延迟：Redis 看连接数、`INFO` 与慢日志，SQL 看连接池占用、锁等待与只读副本。存储恢复后计数停止增长，告警在 5 分钟内熄灭，不需要重启进程。
31. `KxedLivecellAdmissionSaturated`：page 挂载容量、命令排队或上传字节预算连续 10 分钟拒绝。对照 `kxed_livecell_mount_capacity_reject_total`、`kxed_livecell_command_busy_reject_total` 与 `kxed_livecell_upload_budget_reject_total` 找出耗尽的上限，扩容或在内存预算内调高对应 livecell 限额。
32. `KxedResidentDeactivateForced`（critical）：最近 10 分钟有 `deactivate` 超过 `residents.deactivate_timeout` 被取消（`kxed_resident_deactivate_force_total`），它正在保存的实体状态可能没有落盘，下一次激活从上一次成功写入重建。后果与 `KxedRuntimePanicked` 覆盖的 deactivate panic 相同，因此同为 critical。warn 日志 `resident deactivate exceeded deactivate_timeout` 写明 namespace 与停用原因；对照 `kxed_resident_deactivate_in_flight` 与 `kxed_resident_deactivate_seconds_total` 查 `deactivate` 写入的存储，再按业务核对受影响实体的状态。
33. `KxedResidentTimeoutRatioHigh`：某个 owner 进程上超过 5% 的 `activate` 超过 `residents.activate_timeout`，或超过 5% 的 `handle` 超过 `residents.call_timeout`，持续 10 分钟；每秒不到 0.05 次回调的低流量进程不参与判定。调用方收到终局的 `Timeout`，超时的 `handle` 可能只更新了实体的一部分字段。对照 `kxed_resident_activate_in_flight`、`kxed_resident_handle_in_flight` 与对应的 `*_seconds_total` 找出变慢的回调，再查它等待的存储或下游服务。
34. `KxedResidentTickStuck` 或 `KxedEventHandlerStuck`：tick 与 `#[on]` handler 都没有执行时限，卡住只表现为在途数（`kxed_resident_tick_in_flight`、按 `name` 的 `kxed_event_handler_in_flight`）持续大于 0 而完成数（`kxed_resident_tick_total`、`kxed_event_handler_total`）10 分钟不增长，再持续 5 分钟才告警。卡住的 tick 挡住同一实体的调用，调用方收到 `Timeout`；卡住的 Event handler 让该 subscriber 的队列涨满，后续投递计入 `kxed_event_drop_total`。找到 handler 里阻塞的 await，外部调用加 `tokio::time::timeout`，长任务改交 Task。`kxed_resident_tick_in_flight` 是进程合计，其他 tick 仍在完成时单个卡住的 tick 不会让 `KxedResidentTickStuck` 成立；Event 的在途数按 `name` 分开，不受此限。
35. `KxedSearchSyncStatusStalled`：relay 轮次在最近 5 分钟内成功过，但积压统计查询超过 5 分钟没有成功（`kxed_search_sync_status_last_success_timestamp_seconds`），或进程启动以来从未成功而 `kxed_search_sync_status_failure_total` 在增长，持续 5 分钟。此时 `kxed_search_sync_lag_seconds` 与 `kxed_search_sync_pending_rows` 冻结在旧值，`KxedSearchSyncLagHigh` 不会成立。看 warn 日志 `search sync status refresh failed`，再查 outbox 表大小、索引与 GROUP BY 扫描的数据库延迟。relay 本身停滞时由 `KxedSearchSyncRelayStalled` 覆盖，这条不成立。
36. `KxedFabricMeshTickStalled`：最近 10 分钟本进程的 Fabric mesh tick 间隔超过放置探针 TTL（`kxed_fabric_mesh_tick_stall_total`），即 runtime 被 SIGSTOP、CPU 限流或饥饿、阻塞 runtime worker 的代码停住过。停顿期间对端收不到本进程的放置探针，会在对端成立 `KxedPlacementPeerSilent` 或 `KxedFabricSilentSessionReaped`，这不是链路故障。查容器 CPU limit 与 throttling、主机 steal time，以及在 async handler 里做阻塞 IO 或长计算的代码。
37. `KxedDatabaseReleaseCheckFailing`：连接归还池时的检查连续 10 分钟超时或出错（`kxed_database_release_close_total{reason="timeout"|"error"}`，`transaction` 与 `read_only` 是正常关闭，不计入），这些连接被客户端硬关闭，数据库仍在执行被取消的语句，服务端连接数可以超过 `database.max_connections`。语句常在执行中被取消且数据库偏慢：调大 `database.release_ping_timeout`，或调小 `database.statement_timeout`（默认 `30s`，PostgreSQL 上是连接参数 `statement_timeout`，MySQL 与 TiDB 上是连接建立时设置的 `max_execution_time`，只约束只读 SELECT）缩短被取消语句在服务端的存续时间，并按硬关闭连接的数量预留服务端连接上限。机制见 [`plugins/seaorm/README.md`](../../plugins/seaorm/README.md)。
38. `KxedLivecellUploadFailing` 或 `KxedLivecellUploadDiscardFailed`：前者是 `UploadHandler` 的失败比（`kxed_livecell_upload_handler_total{outcome="failed"}` 占 `ok` 与 `failed` 之和）连续 10 分钟超过 10%，每秒不到 0.01 次上传的进程不参与判定；`invalid`（handler 返回的描述符不合法）是应用缺陷，不进分母，避免稀释存储故障。浏览器把这类上传当作 422 拒绝，5xx 指标看不到。查共享上传卷是否写满或只读、对象存储凭据与可达性，以及应用错误日志。后者是最近 10 分钟有 `on_discard` 删除回调失败（`kxed_livecell_upload_discard_total{outcome="failed"}`），没有进入页面的上传文件留在存储上，交给存储回收策略；查合并后的删除失败 warn 日志与上传存储的删除权限。
39. `KxedHttp5xxRatioHigh`（warning，超过 5% 持续 10 分钟）或 `KxedHttp5xxRatioCritical`（critical，超过 25% 持续 5 分钟）：handler 的 `Err` 只表现为状态码，框架不另写日志，这个比例是依赖故障在 HTTP 面的唯一信号。两条都要求进程每秒至少 0.1 个请求，低流量实例上的单个 5xx 不触发。规则只按 `class` 判定，到 dashboard 的路由耗时面板按 `route` 找出出错的路由，再查它调用的数据库、Redis 与下游服务；比例随某次发布上升时回滚。
40. `KxedHttpRequestAbandonRatioHigh`：超过 5% 的请求在响应写出前被客户端断开（`kxed_http_request_abandon_total{reason="client_gone"}` 占响应与放弃之和），持续 10 分钟。依赖变慢时客户端或负载均衡器先超时断开，这些请求没有状态码，5xx 比例不会上升。对照路由耗时与客户端、负载均衡器的超时设置。`shutdown_abort` 是停机时的强制中止，不计入。
41. `KxedPluginNotReady`：某个 plugin 未就绪持续 1 分钟，同时让 `/readyz` 返回 503、`KxedNotReady` 成立；它给出 `KxedNotReady` 的原因，分流见第 1 条。启动期 plugin 就绪前的短暂 0 不满足 1 分钟判据。
42. `KxedFabricHelloVersionMismatched`（critical）：Fabric 握手连续 5 分钟因 HELLO 版本不同被拒绝，两个框架版本的进程在试图组成同一个 mesh。跨 HELLO 版本的进程互相不通，必须整批替换，见 [`deploy/README.md`](../README.md#数据层运维) 的回退兼容窗口。
43. `KxedTopicPartialDeliveryFailing`：同一 job 超过 1% 的 topic 投递只到达部分订阅节点，持续 10 分钟。topic 按 at-most-once 投递，忙的节点上的订阅者丢失这些消息。按 `kxed_fabric_tell_busy_total` 与 `kxed_fabric_inbound_drop_total` 找出忙的节点，降低负载或扩容。
44. `KxedBuildRevisionMismatch`：同一 job 的 `kxed_build_info` 出现多个 `revision` 超过 30 分钟，比一次滚动更新应有的时长更久。卡住的 rollout 或被遗忘的主机仍在用旧代码服务。到 dashboard 的 Build 表找出旧 revision 所在的实例，完成或回滚发布。
45. `KxedFabricWireShapeMismatch`（warning，`for: 30m`）：至少一个已连接的对端对同一个 dispatch、Task、Event 或 Resident 声明了不同的形状指纹（`kxed_fabric_wire_shape_mismatch_peers`），并持续 30 分钟。形状表只做诊断，调用照常收发，兼容与否由 payload 的 serde 规则决定：改了字段类型或加了枚举变体时对端解码失败而不错位执行，Event 由第 17 条覆盖，规则见 [SPEC 第 7.10 节](../../docs/SPEC.md#710-载荷编码与兼容)。滚动更新期间的不符是正常现象；更新结束后仍成立说明有主机停在旧构建，完成或回滚发布。
46. `KxedTaskStorageProcessLocal`：进程处在多节点 mesh 里，Task 存储却是内存库或相对路径 SQLite（`kxed_task_storage_degraded == 1`），任务、结果与 Cron 状态对其他进程不可见，并随本进程丢失。把 `tasks.storage.url` 指向共享的 PostgreSQL、MySQL、TiDB 或 Redis；确属预期时把 `task_storage` 列进 `fabric.allow_process_local`。
47. `KxedTaskUnexplainedSettled`：最近一小时有 Task 记录在每次领取时都无法解码，达到上限后按失败结算、结果为不可读（`kxed_task_unexplained_records_total{outcome="settled"}`）。信封格式相同而声明或内容对不上，多半是任务类型的声明在版本之间改了，或有人手改了数据行。按 error 日志里的任务类型对照已部署的 revision，仍需要时重新提交。本版本读不懂信封格式的记录不结算、不触发这条告警，由第 68 条覆盖。
48. `KxedTaskStorageClockJumped`：两次采样之间 Task 存储时钟相对本进程单调时钟的漂移超过 1 秒加两次往返（`kxed_task_storage_clock_jump_total{direction}`）。租约、到期时间与 Cron occurrence 都用这个时钟，跳变会让租约提前过期或计划延后触发。查数据库主机的 NTP，以及是否发生了切到另一台时钟不同的服务器的故障转移。
49. `KxedSecurityRateBackendFailing`（critical）：限流后端 Redis 在连续 5 分钟的每个 5 分钟窗口里都出错或超过 `security.rate_limit.backend_timeout`，或进程内分档计数表已满（大量来源填满 `/login` 这类低频档）（`kxed_security_reject_total{reason="rate_backend"}`）。限流不放行，受限流的公开路由全部返回带 `Retry-After: 1` 的 503。Redis 只是变慢时 `kxed_plugin_ready{name="redis"}` 仍为 1、readiness 为绿，这条是唯一信号。查 Redis 的可达性、凭据、延迟与连接数，以及 `backend_timeout` 是否留足一次往返的余量。Redis 恢复后计数停止增长，告警在 5 分钟内熄灭。
50. `KxedPresenceAdmissionSaturated`：Presence 连续 10 分钟因 route 名额或 uid 字节预算用尽拒绝新 route（`kxed_presence_admission_reject_total`），这些 bind 返回 `Busy`，发给对应用户的推送找不到 route。每个进程的 Presence table 上限是 262144 条 route 与 64MiB uid 字节，对照 `kxed_presence_uids` 与 `kxed_presence_uid_bytes`，查异常长的 uid 与连接结束后没有释放的 bind。
51. `KxedListenerFailed`：最近 10 分钟 HTTP、TCP 或 UDP listener 遇到 EMFILE、ENFILE、ENOBUFS 一类本端错误（`kxed_listener_error_total{protocol}`）。listener 退避 1 秒后重试、不退出，新客户端在此期间等待或超时，readiness 仍为绿。error 日志 `listener I/O failed; retrying after backoff` 的 `error` 字段给出原因；对照进程与主机的文件描述符上限，查泄漏的连接或文件句柄。
52. `KxedLivecellUploadStoreProcessLocal`：进程已在多节点 mesh 里，Livecell `UploadHandler` 却声明 `ProcessLocal` 或没有声明 `UploadLocality`（`kxed_livecell_upload_store_degraded == 1`），其他进程上的页面读不到它保存的文件。把上传写到全集群可读的共享存储，并在 handler 上声明 `UploadLocality::Shared`，见 [`docs/LIVECELL.md`](../../docs/LIVECELL.md)。
53. `KxedSessionStoreProcessLocal`、`KxedCacheProcessLocal`：进程启动时没有 seeds、运行期才被别的进程加入集群，而 session store 或 cache 仍在本进程内存里且未承认（`kxed_session_store_degraded`、`kxed_cache_degraded` 为 1）。启动时已带 seeds 的进程在同样情况下未承认就拒绝启动，所以这两条只覆盖运行期加入。session 落到别的进程就丢失，cache 失效不跨进程。设 `redis.url` 并把 `session.backend` 与 `cache.backend` 显式写成 `redis`，session 也可以编入任一 `seaorm-*` feature、注册连共享数据库的 `SeaOrmPlugin` 并设 `session.backend = "database"`；确属预期时把 `session` 或 `cache` 列进 `fabric.allow_process_local`。
54. `KxedSecurityRateLimitProcessLocal`：限流按进程计数而进程处于集群（`kxed_security_rate_limit_process_local_clustered == 1`），一个客户端分散到 N 个进程时拿到 N 倍额度。把 `rate_limit` 列进 `fabric.allow_process_local` 只让这样的进程能启动，不把 gauge 清零；要消除告警就设 `redis.url` 并写 `security.rate_limit.backend = "redis"`，在 Redis 里共用一个计数（facade feature `security-redis`），确属预期时对该部署 silence 这条告警。full-backend 配了 `redis.url` 的 k8s 与 EC2 多实例对外 preset 上这条告警不成立；compose `split` 与 EC2 `kxed-background.env` 这类没有 Redis 的多进程拓扑在 `fabric.allow_process_local` 里承认了 `rate_limit`，这条告警会成立。
55. `KxedEventDurableSkipped`：最近 15 分钟有绕过 facade 的 capability 层发布（`kxed_event::EventService::emit` 或 `kxed_event::AppCtxEventFanout`）发给有 durable 订阅者的 Event（`kxed_event_durable_skip_total{name}`），durable 订阅者没有执行，也没有落盘；混合订阅时其余订阅者照常执行。把发布方改成 kxed 的 `ctx.emit(event).await`，它投递全部订阅者；副作用仍需要时从业务记录重放。
56. `KxedTaskUnregisteredNameStuck`：启动时 Task 存储里有未结束的记录，其名字不匹配任何已注册的声明或 `aliases`（`kxed_task_unregistered_name_records`），常见于队列里还有任务时改名或删除了 Task 类型，没有进程会执行它们。warn 日志写明每个名字与条数；给新声明加 `aliases` 认领旧名字，或确认作废后取消这些记录。
57. `KxedHttpSseDropSustained`：SSE 订阅者的 64 条缓冲持续写满，topic 事件被丢弃（`kxed_http_sse_drop_total`），客户端漏收更新而没有错误。查客户端网络与代理缓冲，降低该 topic 的发布速率，或让客户端重连后重新同步状态。
58. `KxedHttpGrpcStreamDrainCancelled`：停机时 drain 窗口用完仍有流式 gRPC 调用未结束，它们以 grpc-status 1（CANCELLED）结束（`kxed_http_grpc_stream_drain_cancel_total`），客户端要到别的进程重试。每次发布都出现时，让客户端更早响应 GOAWAY 重连，或延长部署的停机宽限期。
59. `KxedLogLineDropped`：最近 10 分钟 `kxed::logging` 安装的 stdout 写入器缓冲写满（默认 8192 行），新日志行被丢弃而不阻塞请求线程（`kxed_log_line_drop_total`），这段时间的进程日志不完整，排障时不能把缺失的 warn 或 error 当作没发生。查读取 stdout 的采集器或容器日志驱动是否卡住、其下磁盘是否变慢，以及 `RUST_LOG` 级别下的日志量。应用自己安装 subscriber 时不导出这个指标，这条告警也不会成立。
60. `KxedFlyLoginLimitSaturated`：最近 5 分钟 `SeaOrmAccountService` 的账户维度登录额度（`limit="account"`）或两步验证额度（`limit="two_factor"`）满额（`kxed_fly_login_limit_saturation_total`），通常是分散来源猜密码或密码已泄露。满额 warn 每进程每分钟只写一条，逐个账户排查查 `fly_login_limits` 表的 `account:` 行与 `fly_users` 的 `challenge_failures`；在入口按 IPv4 地址段与 IPv6 /48 限流，同一账户反复撞满两步验证额度时强制改密码。没有用 Fly 参考账户服务的部署不导出这个指标。
61. `KxedTaskCronReconcileRetired`：最近 15 分钟有进程在启动对账时取消了本构建不再声明的命名 `App::cron` 计划（`kxed_task_cron_reconcile_retire_total`）。发布本来就删掉了这些计划时是预期结果。代次缺省是构建时刻，旧构建撤不掉新构建的计划；如果更新的构建还声明它们，说明这个进程配了 `tasks.cron.generation` 覆盖值且不低于新构建的代次，删掉覆盖值后重启一个新构建的进程，计划随声明重新写回。被取消的计划 id 写在那次启动的 warn 日志里。
62. `KxedTaskCronReconcileFailed`：最近 15 分钟有进程的 `App::cron` 对账在有界重试后仍失败（`kxed_task_cron_reconcile_failure_total`），本构建不再声明的命名计划照常触发。存储不可用、过载这类瞬时错误由后台每隔 `tasks.storage.lease_duration` 再对账，成功前每轮失败都计数；其他错误要等下次启动。warn 日志给出错误；先恢复 Task 存储，必须立即停掉的计划用 `TaskService::cron_schedules` 列出后经 `lookup_cron` 逐个 `cancel`。
63. `KxedTaskDeadLettered`：最近 10 分钟有 Task 重试用尽或以结局已定的错误失败，进入死信（`kxed_task_terminal_total{state="dead"}`）。durable Event 的投递是名为 `kxed.event.durable` 的 Task，同样计入。用 `TaskService::dead_letters` 列出死信，每条的 `failure` 给出最后一次失败的 code 与文本，durable 投递的文本写明订阅者与 Event 名；按 code 修好原因（code 含义见 [SPEC 第 7.9 节](../../docs/SPEC.md#79-event) 与第 12.1 节）后用 `requeue_dead` 重放，确认作废的用 `purge_dead` 删除。
64. `KxedDatabasePoolNearLimit`：业务代码借出的连接连续 10 分钟不低于 `database.max_connections` 的九成（`kxed_database_pool_connections{state="in_use"}` 比 `kxed_database_pool_connection_limit`，由健康探测每个周期采样一次）。再往上就是 `KxedDatabasePoolSaturated`。按 `kxed_database_query_duration_seconds` 的 `operation` 与慢语句日志找出长时间占着连接的语句与事务，再在服务端上限内调高连接数或扩容。
65. `KxedDatabaseQueryLatencyHigh`：某一类语句（`operation`）的平均耗时连续 10 分钟超过 1 秒，每秒不到 0.05 条的类别不参与。设置 `database.slow_statement_threshold` 让超过阈值的语句进日志（target `sqlx::query`，不带绑定参数），再查缺失的索引、锁等待与数据库负载。
66. `KxedTaskQueueWaitHigh`：某个队列的 Task 从可以执行到开始执行的等待，p95 连续 10 分钟超过 60 秒（`kxed_task_queue_wait_seconds`，按 `job` 与 `queue` 汇总全部进程）。等待从记录可执行的时刻算起：立即提交是接纳时刻，延迟提交与重试是到期时刻，持久任务由别的进程领取时按存储记下的时刻计算。`name` 标签指出是哪些声明在等。先用 `task queue list` 看队列是否被暂停，再看 `kxed_task_running_items` 是否顶到并发上限；用 `./app task queue update <queue> --concurrency <n>` 立即调高各进程的并发（事后用 `--reset-concurrency` 撤销），或改 `tasks.queues` 长期调高、增加领取这个队列的进程，或把慢的声明移到单独的队列。
67. `KxedTaskReadyBacklogGrowing`：某个进程的待执行队列 30 分钟内没有清空过、比 30 分钟前更长，并且持续 15 分钟（`kxed_task_ready_items`）。这个 gauge 只数本进程已接纳或已领取、在等执行名额的 Task；共享存储里还没被领取的积压用 `TaskService::backlog()` 或 `task list` 查看，按声明设阈值的写法见 [`examples/task-queues`](../../examples/task-queues/README.md#积压告警)。对照 `kxed_task_running_items` 与 `tasks.concurrency`，在 `kxed_task_duration_seconds` 里按 `name` 找变慢的声明，再增加进程或并发。
68. `KxedTaskForeignFormatReleased`：最近 15 分钟本进程领到了读不懂信封格式的 Task 记录（`kxed_task_unexplained_records_total{outcome="foreign_format"}`），它们由更新的 binary 或比本进程读得懂的最旧格式更旧的 binary 写入。本进程不执行、不结算，每个租期释放一次，记录一直不结束。按 [回退到上一版 binary](../README.md#回退到上一版-binary) 整批替换的过程中出现是预期的，旧进程退出后停止；之后仍成立说明没有进程能执行它们（`N=1` 时总是如此）。用 `./app task list --foreign-format` 列出，确认读得懂这种格式的进程都已退出后用 `./app task cancel --foreign-format --force` 取消，仍需要的工作重新提交。
69. `KxedAuthLoginLimitSaturated`：最近 5 分钟有账户撞满 `AuthPlugin` 的账户维度登录额度或两步验证额度（`kxed_auth_login_limit_saturation_total`），通常是分散来源猜密码或密码已泄露。规则不按 `limit` 过滤，两个取值都会触发。`limit="account"` 是 `with_accounts()` 账户表的 `ACCOUNT_LOGIN_QUOTA`，满额期间每个来源每个窗口仍放行一次，对应 warn `account-wide login failures reached the limit`，`bucket` 字段是 guard 与账户 id。`limit="two_factor"` 是两步登录第二步或 TOTP 确认撞上 `TWO_FACTOR_QUOTA`，自己实现 `TwoFactorAccounts` 的应用不用账户表也会计数，对应 warn `two-factor failures reached the limit`，`user` 字段是 guard 与账户 id。计数在限流器里，不在表里，两条 warn 都是每进程每分钟只写一条；账户表的用户名用 `auth user show --id <id>` 对出。在入口按 IPv4 地址段与 IPv6 /48 限流，同一账户反复撞满任一额度时强制改密码。只在启用了 `with_accounts()`、两步登录或 TOTP 确认的部署上计数。
70. `KxedFabricClusterConsistentMismatched`（warning，`for: 15m`）：本进程持续 15 分钟看到集群一致键摘要与自己不同的成员（`kxed_fabric_cluster_consistent_mismatch_total` 在不一致期间每次成员刷新都增长），例如 `residents.placement.*`、`fabric.placement.quorum`、`app.key` 或 `tasks.storage.namespace` 在各进程取值不同。对端照常入网，但放置推理、签名与共享存储的 key 空间可能在进程之间不一致。扩缩容滚动期间新旧 `fabric.placement.expected_nodes` 短暂并存属预期；持续成立时在每台机器上跑 `config check`，对比 `cluster_consistent` 行，按同一份配置与构建重新部署不同的那几台，键表见 [集群一致键](../../docs/CONFIGURATION.md#集群一致键)。

这一组告警的持续时间按规则逐条如下，短促的尖峰都不会触发：

| 告警 | 持续时间 | severity |
|---|---|---|
| `KxedHttpAdmissionSaturated`、`KxedUdpHandlerSaturated`、`KxedPresenceAdmissionSaturated`、`KxedResidentMailboxSaturated`、`KxedResidentTimeoutRatioHigh`、`KxedSecurityRateLimitSustained`、`KxedDatabasePoolSaturated`、`KxedDatabaseReleaseCheckFailing`、`KxedDatabasePoolNearLimit`、`KxedDatabaseQueryLatencyHigh`、`KxedSearchSyncLagHigh`、`KxedSearchSyncRelayStalled`、`KxedLivecellAdmissionSaturated`、`KxedLivecellUploadFailing` | `for: 10m` | warning |
| `KxedResidentTickStuck`、`KxedEventHandlerStuck` | 10 分钟窗口加 `for: 5m` | warning |
| `KxedSearchSyncStatusStalled`、`KxedLivecellUploadStoreProcessLocal`、`KxedSessionStoreProcessLocal`、`KxedCacheProcessLocal`、`KxedSecurityRateLimitProcessLocal` | `for: 5m` | warning |
| `KxedAuthSessionStoreFailing`、`KxedSecurityRateBackendFailing` | `for: 5m` | critical |
| `KxedSearchDeadLettered`、`KxedFabricMeshTickStalled`、`KxedLivecellUploadDiscardFailed`、`KxedListenerFailed` | 无 `for`，最近 10 分钟出现一次即成立 | warning |
| `KxedFlyLoginLimitSaturated`、`KxedAuthLoginLimitSaturated` | 无 `for`，最近 5 分钟出现一次即成立 | warning |
| `KxedResidentDeactivateForced` | 无 `for`，最近 10 分钟出现一次即成立 | critical |

计划内扩缩容与滚动更新期间它们不应成立，超过一个发布窗口仍成立就是容量不足或依赖故障，不要靠 silence 掩盖。`KxedResidentDeactivateForced` 在发布窗口内同样不 silence。它覆盖进程运行期间（`idle`、`relocated`、`superseded` 等停用）的强制取消；停机阶段的指标多半来不及被采集，这时的强制取消由 `ResidentPlugin` drain 返回的 cleanup error 与进程退出码报告，发布流程必须检查它们，见 [`docs/RESIDENT.md`](../../docs/RESIDENT.md)。

`KxedPlacementDegraded` 会在计划内滚动更新期间短暂成立，`for: 2m` 已经覆盖正常收敛；发布窗口内可以 silence 它，但不能 silence `KxedPlacementUnavailable`。

计划内滚动更新期间还会短暂成立 `KxedResidentCallRetryRatioHigh`、`KxedPlacementClaimBackpressureRatioHigh` 与 `KxedEventDecodeRejected`：三条的判据都是比例或持续时间，正常收敛与正常升级窗口不满足。超过一个发布窗口仍然成立就是故障，不要靠延长 silence 掩盖。`KxedPlacementNeverPrimed` 与 `KxedPlacementFenceSkewed` 任何时候都不 silence。

PSK 轮换窗口内成立的是 `KxedFabricGossipAuthRejected`、`KxedFabricLiveNodesDeclined`、`KxedFabricSessionMismatch` 与 `KxedPlacementDegraded{reason="quorum"}`：持不同密钥的两组进程互相不可见，两个半区都达不到多数派。互相不可见的进程不会互相 dial，`KxedFabricDialFailed` 不因密钥不一致成立。`KxedFabricGossipAuthRejected` 在收到对方 gossip datagram 的一侧成立：它的计数是集群名相同、密钥标识（由 PSK 派生）不同的 datagram；整批替换完成、计数停止增长后它在 5 分钟内熄灭。轮换按整批替换执行，见 [`SECURITY.md`](../../SECURITY.md)。

`KxedPlacementQuorumUndersized` 的判据是 `kxed_fabric_peak_live_nodes`，即本进程见过的活节点数高水位，不是当前 tick 的活节点数。因此密钥不一致或网络分区导致的节点数下降不会让它熄灭，少数派一侧同样报警。对端收到 SIGTERM 优雅退出时会广播 Departing，高水位随之下降，所以滚动更新里 Terminating Pod 造成的短暂超额与计划内缩容都会自动跟随新规模。crash、SIGKILL 或分区不发 Departing，高水位保持；确认是计划内的缩容后，重启进程，或由应用调用 `Running::reset_fabric_peak_live_nodes()`（`kxed::App` 启动后返回的 `Running` 上的方法，返回复位后的高水位，不提供 HTTP 端点），之后告警按新规模判定。

`KxedHttp5xxRatioCritical` 成立时 `KxedHttp5xxRatioHigh` 通常也已成立，需要只通知一条时在 Alertmanager 里用 `inhibit_rules` 让前者按 `job`、`instance` 抑制后者。`KxedPluginNotReady` 与 `KxedNotReady` 同时成立时处理前者即可，后者随之熄灭。

## 经 OpenTelemetry Collector 汇入

`otel` 构建打开 `telemetry.metrics.enabled`（缺省）时，每个 `telemetry.metrics.interval` 把 management 端口 `/metrics` 的同一份内容经 OTLP/HTTP 推到 `/v1/metrics`：全部 `kxed_*` 指标与应用 `metrics::` 埋点，名字与标签不变，counter 是单调的 cumulative Sum，gauge 是 Gauge，histogram 保留桶界，summary 保留分位数；另有 `http.server.request.duration`、`http.server.active_requests` 两项 semconv 指标。指标后端只接 OTLP 时，Collector 只需要 OTLP receiver：

```yaml
receivers:
  otlp:
    protocols:
      http: {}
service:
  pipelines:
    metrics:
      receivers: [otlp]
      exporters: [otlp]
```

同一批进程不要再用 prometheus receiver 抓 `/metrics` 汇入同一个后端，否则每条序列都有两份。上面的告警规则与 dashboard 用的是 Prometheus 指标名，经 Collector 转存到别的后端时按该后端的命名规则核对。

## Dashboard

[`grafana-kxed.json`](grafana-kxed.json) 是 Grafana dashboard JSON model，按八个分区排列：Build（每个进程的 `kxed_build_info`）、Readiness（`kxed_ready` 与 `kxed_plugin_ready`）、HTTP（按 class 的请求速率、5xx 与放弃比例、admission 拒绝与 handler 超时、在途请求、按 route 的 p50/p95/p99）、Task（存储错误、队列、按 mode 与 state 的 p95 耗时、按队列的 p95 等待、按声明名的 p95 耗时与 p95 等待）、Database（按 `operation` 的 SQL 语句 p95，取 `kxed_database_query_duration_seconds` 这个 summary 各进程 `quantile="0.95"` 的最大值；按 `state` 的连接池占用与 `database.max_connections` 上限）、Fabric（活节点与 session、按目的地的 Busy 比、inbound drop、HELLO 版本与 wire 形状）、Placement 与 Resident（degraded 原因、放置 readiness、调用重试比）和 Event 与 topic（按 Event 名字的丢弃、topic 部分投递）。告警里的比例面板与对应规则用同一个表达式。

导入：Grafana 的 Dashboards -> New -> Import 上传该文件，在 `DS_PROMETHEUS` 输入里选抓取 kxed 的 Prometheus 数据源。两个模板变量 `job` 与 `instance` 从 `kxed_ready` 的标签取值，默认全选；抓取配置按上文保留唯一 `instance` 与共享 `job` 时变量才有意义。dashboard 只引用框架的 `kxed_*` 指标，plugin 自己的指标（session、search、livecell 等）按需另建面板。`tests/deploy/container-smoke.sh` 对真实进程抓取 `/metrics`，断言 dashboard 与 `prometheus-service.yaml` 引用的每个框架指标都有 `# TYPE` 行，指标改名时该检查失败。
