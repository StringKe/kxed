# Prometheus 监控

本目录提供 kxed 生产环境的四份标准 Prometheus 告警规则、十三份规则单元测试与一份 Grafana 看板模型；上线时必须将四个规则文件同时加载进 `rule_files`，缺任一文件都会漏掉对应故障面的告警。

| 文件 | 告警数 | 覆盖的告警 |
| --- | --- | --- |
| [`prometheus-rules.yaml`](prometheus-rules.yaml) | 三十二条 | target 存活与 Watchdog、readiness、Task 存储错误与延迟、Fabric 成员与 mesh 认证、放置面 quorum 与 fence、Resident 重试与 tick、Event 解码与 HTTP session 淘汰/超限 |
| [`prometheus-overload.yaml`](prometheus-overload.yaml) | 二十七条持续限载、饱和、回调超时与卡住、依赖存储故障告警 | 协议与 Presence 准入饱和、Resident 邮箱与回调超时/卡住、Event 与 runtime 停顿、限流与登录额度、数据库连接池与慢语句、search 同步与死信、认证/session 存储及 Livecell 资源与上传 |
| [`prometheus-service.yaml`](prometheus-service.yaml)（group `kxed-service`） | 十七条服务质量、版本、配置与进程内数据告警 | HTTP 5xx 与放弃比例、plugin 未就绪、Fabric HELLO/wire/一致键失配、topic 部分投递、多 revision 并存、进程内数据面降级、Task 异常记录/时钟跳变与日志丢行 |
| [`prometheus-delivery.yaml`](prometheus-delivery.yaml)（group `kxed-delivery`） | 八条投递缺失与投递延迟告警 | 普通 emit 跳过 durable 订阅者、未注册名 Task 滞留、停机流式 gRPC 取消、`App::cron` 对账取消或失败、死信写入、Task 队列等待过长与待执行队列增长 |

## 规则校验与采集配置

部署或升级规则前，使用与生产一致的 `promtool`（`tests/deploy/static.sh` 在 `KXED_DEPLOY_DOCKER=1` 下固定使用 Prometheus 3.14.0 镜像）执行语法检查与全量正负向单测（格式见 [Prometheus 规则测试文档](https://prometheus.io/docs/prometheus/latest/configuration/unit_testing_rules/)）：

```bash
promtool check rules deploy/observability/prometheus-rules.yaml \
  deploy/observability/prometheus-overload.yaml \
  deploy/observability/prometheus-service.yaml \
  deploy/observability/prometheus-delivery.yaml
promtool test rules deploy/observability/prometheus-*.test.yaml
```

十三份单元测试文件与覆盖范围：

| 测试文件 | 验证范围 |
| --- | --- |
| [`prometheus-rules.test.yaml`](prometheus-rules.test.yaml) | readiness、Task 存储错误、mesh 认证与 seed、quorum 欠配与 Livecell 转发 |
| [`prometheus-fabric.test.yaml`](prometheus-fabric.test.yaml) | 成员下降、full-mesh session 不一致、Busy 比与 inbound drop |
| [`prometheus-service.test.yaml`](prometheus-service.test.yaml) | `kxed-service` 组中除集群一致键失配外的十六条规则 |
| [`prometheus-service-consistency.test.yaml`](prometheus-service-consistency.test.yaml) | 集群一致键摘要与对端失配 |
| [`prometheus-delivery.test.yaml`](prometheus-delivery.test.yaml) | `kxed-delivery` 组全部规则 |
| [`prometheus-overload.test.yaml`](prometheus-overload.test.yaml) | 准入、UDP、Resident 邮箱、限流、连接池、search 同步滞后/停滞、死信、认证/session 存储与 Livecell 资源拒绝 |
| [`prometheus-handler.test.yaml`](prometheus-handler.test.yaml) | Resident deactivate 强退、回调超时比、tick/Event 卡住与 runtime 停顿 |
| [`prometheus-dependency.test.yaml`](prometheus-dependency.test.yaml) | 数据库归还检查、search 统计停滞、Livecell 上传失败与存储分裂、共享限流、登录额度满额、Presence 准入与 listener 错误 |
| [`prometheus-database.test.yaml`](prometheus-database.test.yaml) | 数据库连接池接近上限与慢语句 |
| [`prometheus-storage.test.yaml`](prometheus-storage.test.yaml) | Task 存储高延迟 |
| [`prometheus-placement.test.yaml`](prometheus-placement.test.yaml) | 放置面、Resident 与 Event |
| [`prometheus-session.test.yaml`](prometheus-session.test.yaml) | HTTP session 淘汰与超限 |
| [`prometheus-availability.test.yaml`](prometheus-availability.test.yaml) | target 离线、缺失与 Watchdog |

目标抓取与 Alertmanager 心跳配置清单：

- **EC2 抓取**：采集本机 `http://127.0.0.1:9090/metrics`（公网与业务端口均回 404）；同机 Prometheus agent 必须用 `--web.listen-address` 改用非 `9090` 端口。
- **Kubernetes 抓取**：必须通过 Pod discovery（或显式 PodMonitor）按 `prometheus.io/scrape=true`、`prometheus.io/port=9090`、`prometheus.io/path=/metrics` 直接抓全部 `public` 与 `background` Pod（切勿只抓 `kxed-http` Service 漏掉 `background`），并保留 `namespace`、`pod`、`app.kubernetes.io/component` 标签。
- **标签与 Job 约束**：同一部署共享同一个 `job`（默认 `kxed`，若改名须同步替换 `KxedTargetDown` 与 `KxedTargetAbsent` 中的 `job="kxed"`），每个实例拥有唯一 `instance`。
- **Watchdog 死信开关**：`Watchdog` 常驻触发且严禁被 silence 或 inhibit，必须在 Alertmanager 单独路由到外部心跳监控服务，验证告警链路自身存活：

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
      - url: https://heartbeat.example.com/kxed
        send_resolved: false
```

## 告警处置速查

值班收到告警时按以下优先级与分流步骤排查处置：

0. **`KxedTargetDown` / `KxedTargetAbsent`**：`up{job="kxed"} == 0` 满 1m 查进程假死（EC2 有 [`kxed-liveness.timer`](../ec2/README.md) 自愈）、`9090` 端口与容器/系统日志并重启；`absent` 满 5m 查 Prometheus 服务发现与 `job` 名配置。
1. **`KxedNotReady`**：确认网关已摘流，再查 `kxed_plugin_ready{name}`：若为 `0`（伴随 `KxedPluginNotReady`）排查对应 `redis`/`seaorm` 可达性与延迟（恢复后超 `health_check_failure_threshold` 自动转绿）；若全为 `1` 而 `kxed_ready == 0`，请求 `9090/readyz` 读 503 `reason:` 行（`starting`、`draining`、`runtime task failed`、`transport task exited` 查日志，`fabric not accepting` 与 `placement degraded` 转第 2、12 条）。
2. **`KxedFabricSessionMismatch` / `KxedFabricLiveNodesDeclined` / `KxedFabricSeedResolveFailed`**：前两条查 `KXED__FABRIC__CLUSTER__ADVERTISE`、`KXED__FABRIC__GOSSIP__ADVERTISE`、安全组与 NetworkPolicy；seed 连续 10m 解析失败（日志 `fabric seed resolution failed`，孤立在 1 节点回 503）查 `fabric.seeds`、headless Service 与集群 DNS。
3. **`KxedFabricOverCapacity`**：活节点数超过 32 上限导致 HRW 截断、放置面 fail-closed（连接面仍存活不报 5xx），立即将集群缩回 32 进程以内。
4. **`KxedPlacementPeerSilent` / `KxedFabricSilentSessionReaped` / `KxedFabricDialFailed`**：gossip 存活但 TCP 不可达（3s 缺探针、quorum 报告满 15s 后 `kxed_fabric_placement_excluded_peers` 上升迁移）；先查全 job 是否有实例 `kxed_fabric_mesh_tick_stall_total` 增长（转第 36 条查 CPU/阻塞），无停顿时查防火墙空闲断开、NAT、`7900` 端口策略与 PSK。
5. **`KxedFabricBusyRatioHigh` / `KxedFabricInboundDropped`**：对照 `kxed_task_ready_items` 与 `kxed_fabric_credit` 排查连接扇出放大或消费过慢，按 at-most-once 语义执行业务补偿。
6. **`KxedFabricUserConvergenceFanoutRatioHigh`**：超 10% `Dest::User` 推送因缺路由退化为全网广播；查 `kxed_presence_sync_failing_peers` 与 `kxed_presence_sync_failure_total`（`reason="no_route"` 对照对端 `kxed_presence_sequence_ahead_reject_total` 修正超 24h 时钟偏差，`kxed_presence_resync_request_total` 持续增长查广播丢包）。
7. **`KxedRuntimePanicked`**：handler、Mapper/Reducer、Event、dispatch 或 Resident 回调发生 panic（Task 见 `kxed_task_panic_total{phase}`）；从结构化日志定位声明名与 `TaskId`，核对幂等状态后重放。
8. **`KxedLivecellForwardFailing`**：跨节点页面转发失败，检查 owner 节点存活、mesh session 及 `livecell.forward` 并发与速率预算。
9. **`KxedFabricForeignSettled`**：收到非本 session 登记的结算帧并丢弃，按协议异常定位发送端实例。
10. **`KxedFabricGossipAuthRejected` / `KxedFabricAuthRejected`**：5m 内收到同集群名但不同 `fabric.psk` 的 gossip 包或 Noise 握手失败；排除 PSK 轮换窗口后，清查私网内未授权进程及安全组/NetworkPolicy 放行范围。
11. **`KxedPlacementQuorumUndersized`**：`fabric.placement.quorum` 低于历史峰值活节点 `kxed_fabric_peak_live_nodes` 的多数派，存在对称分区双主风险；将 `expected_nodes` 对齐稳态副本数并上调 quorum 至 `N/2 + 1`（缩容复位方法见下节）。
12. **`KxedPlacementUnavailable` / `KxedPlacementDegraded`**：Resident 调用返回 `Unavailable`，按 `reason` 标签分流：`quorum` 查组网与副本数，`empty` 查是否有开启 `tasks.execution` 与 resident hosting 的节点，`over_limit` 缩回 32 节点内。
13. **`KxedPlacementNeverPrimed`**：进程启动后从未成功刷新放置租约（notify 按 `reason="bootstrapping"` 丢弃），排查 gossip 可达性、PSK 一致性及本节点 capability 开关。
14. **`KxedPlacementFenceSkewed`**：观测到秒基数超前本机墙钟的 fence（领先超 24h 时拒绝吸收且 `kxed_placement_claim_total{outcome="timeout"}` 增长），立即校准全体主机 NTP/chrony 并比对 `kxed_placement_fence_skew_max_seconds`。
15. **`KxedResidentCallRetryRatioHigh` / `KxedPlacementClaimBackpressureRatioHigh`**：调用平均重试超 0.2 次查组网收敛与续租；接管探测超 10% 遇对端背压查前任节点 Busy 比与 `kxed_fabric_credit`，必要时调低 `residents.placement.claim_concurrency`。
16. **`KxedResidentTickFailing`**：超 5% 周期 tick 返回错误（框架不重试单轮 tick），排查对应 handler 日志、下游存储与提交的 Task。
17. **`KxedEventDecodeRejected`**：升级窗口结束后 `kxed_event_decode_reject_total` 仍增长，说明新旧版本混跑了不兼容字段类型或新增枚举变体；完成全量升级后按业务幂等重放。
18. **`KxedTaskStorageFailing`**：Task 存储报错或 `kxed_task_reject_total{reason="storage"}` 持续触发；查 warn 日志 `Task storage backend call failed` 与 `kxed_task_storage_error_total{operation}`，修复磁盘满、只读库或连接异常（重提未知任务前先核对原 `TaskId`）。
19. **`KxedSessionEvictionSustained`**：进程内已登录会话池连续 15m 触发容量淘汰（匿名池 `kxed_session_anonymous_evict_total` 不报警）；调高 `session.memory.max_entries`、缩短过期时间或迁至共享 Redis。
20. **`KxedSessionRecordRejected`**：`kxed_session_record_reject_total` 增长（`write` 回 500，`load` 删除超限旧会话导致掉线）；将大体积数据移出 session 改存服务端数据库，或核对滚动期间 `session.max_record_bytes` 是否被调小。
21. **`KxedTaskStorageLatencyHigh`**：`kxed_task_storage_operation_seconds_total` 单操作平均耗时连续 10m 超 0.5s，易压缩 `claim`/`renew` 租约余量引发重复执行；排查数据库慢查询、锁竞争与 IOPS，必要时扩容或同步调大租期与 `tasks.control_timeout`。
22. **`KxedHttpAdmissionSaturated`**：`kxed_http_request_admission_reject_total` 或 `kxed_connection_admission_reject_total{protocol}` 因 `reason="busy"` 连续 10m 拒单；扩容实例或在内存预算内调高并发上限。
23. **`KxedUdpHandlerSaturated`**：在途 `kxed_udp_handler_in_flight` 打满导致按 `reason="handler_capacity"` 持续丢包；优化慢 handler 或扩容消费端。
24. **`KxedResidentMailboxSaturated`**：Resident 邮箱因 `full`/`bytes`/`closed` 持续拒单回 `Busy`；查 `kxed_resident_mailbox_depth`、`kxed_resident_handle_in_flight` 与 `kxed_resident_handle_seconds_total` 定位热点 key 或慢存储调用。
25. **`KxedSecurityRateLimitSustained`**：公网限流连续 10m 每秒拒单超 1 次；恶意流量在边缘网关封禁，正常业务增长则调高 `security.rate_limit` 的 `requests_per_second` 与 `burst`。
26. **`KxedDatabasePoolSaturated`**：业务连接池耗尽而独立健康探测池仍通（`/readyz` 保持 200）；排查慢 SQL 与长事务锁等待，在数据库上限内调大 `database.max_connections` 或扩容。
27. **`KxedSearchSyncLagHigh`**：最旧未同步 outbox 行（`kxed_search_sync_lag_seconds`）超 5m 并持续 10m；结合 `kxed_search_sync_relay_round_failure_total`、`kxed_search_sync_relay_last_success_timestamp_seconds`、`kxed_search_sync_pending_rows` 及 `outcome="abandoned"` warn 日志排查检索引擎写入吞吐与 `timeout` 配置。
28. **`KxedSearchSyncRelayStalled`**：relay 近 5m 有失败且超 5m 无成功轮次（持续 10m，lag 指标停滞低估积压）；排查 outbox 数据库连接、凭据与 relay warn 日志。
29. **`KxedSearchDeadLettered`**：近 10m 有记录写入 `kxed_search_dead_letter`；读取死信错误修复 mapping 冲突或超限文档后重放（凭据错误不进死信，见 [`SYNC.md`](../../crates/plugins/docs/SEARCH-SYNC.md)）。
30. **`KxedAuthSessionStoreFailing`（critical）**：认证、授权或会话后端连续 5m 报错返回 503，按以下三项指标分流修复 Redis/SQL 可达性与慢查询（恢复后 5m 自动熄灭）：
    - **认证侧**：查 `kxed_auth_unavailable_total{reason}`、`kxed_auth_store_timeout_total{guard,source}` 与 warn 日志 `authentication unavailable`。
    - **授权侧**：查 `kxed_authz_decisions_total{outcome="unavailable",guard}` 与 warn 日志 `authorization unavailable`。
    - **会话侧**：查 `kxed_session_backend_error_total{operation}` 与 warn 日志 `session backend call failed`（`encode`/`decode` 为格式异常，其余为存储不可用）。
31. **`KxedLivecellAdmissionSaturated`**：对照 `kxed_livecell_mount_capacity_reject_total`、`kxed_livecell_command_busy_reject_total` 与 `kxed_livecell_upload_budget_reject_total` 找出连续 10m 打满的限额，扩容或调高对应预算。
32. **`KxedResidentDeactivateForced`（critical）**：`kxed_resident_deactivate_force_total` 增长，表示 `deactivate` 超出 `residents.deactivate_timeout` 被强行取消，实体状态可能未落盘；查 warn 日志 `resident deactivate exceeded deactivate_timeout` 与 `kxed_resident_deactivate_seconds_total`，修复慢存储并核对业务状态。
33. **`KxedResidentTimeoutRatioHigh`**：超 5% 的 `activate` 或 `handle` 连续 10m 超时（客户端收 `Timeout`）；结合 `kxed_resident_activate_in_flight`、`kxed_resident_handle_in_flight` 与对应 `*_seconds_total` 排查下游慢依赖。
34. **`KxedResidentTickStuck` / `KxedEventHandlerStuck`**：`kxed_resident_tick_in_flight` 或 `kxed_event_handler_in_flight{name}` 大于 0 但完成计数（`kxed_resident_tick_total`、`kxed_event_handler_total`）停滞满 15m（撑满队列会计入 `kxed_event_drop_total`）；为外部 IO 补 `tokio::time::timeout`，长耗时逻辑迁入 Task。
35. **`KxedSearchSyncStatusStalled`**：relay 正常但积压统计查询（`kxed_search_sync_status_last_success_timestamp_seconds` / `kxed_search_sync_status_failure_total`）超 5m 失败，导致 lag 指标冻结；查 warn 日志 `search sync status refresh failed` 并优化 outbox 表索引与清理。
36. **`KxedFabricMeshTickStalled`**：本节点 `kxed_fabric_mesh_tick_stall_total` 增长（导致对端误报第 4 条静默告警）；排查容器 CPU throttling、宿主机 steal time 或 async 线程内的同步阻塞代码。
37. **`KxedDatabaseReleaseCheckFailing`**：`kxed_database_release_close_total{reason="timeout"|"error"}` 连续 10m 增长，客户端断连后数据库仍在跑未结束语句；调大 `database.release_ping_timeout` 或调小 `database.statement_timeout`（见 [`crates/plugins/docs/SEAORM.md`](../../crates/plugins/docs/SEAORM.md)）。
38. **`KxedLivecellUploadFailing` / `KxedLivecellUploadDiscardFailed`**：前者为 `kxed_livecell_upload_handler_total{outcome="failed"}` 占比连续 10m 超 10%（客户端收 422），查上传卷与对象存储；后者为 `kxed_livecell_upload_discard_total{outcome="failed"}` 增长，查存储删除权限并清理残留文件。
39. **`KxedHttp5xxRatioHigh`（>5% 满 10m） / `KxedHttp5xxRatioCritical`（>25% 满 5m）**：到 Grafana 按 `route` 定位高错误路由，排查其下游数据库、Redis 或外部服务；随新版本上线出现时立即回滚。
40. **`KxedHttpRequestAbandonRatioHigh`**：`kxed_http_request_abandon_total{reason="client_gone"}` 占比连续 10m 超 5%，说明后端响应慢于客户端或网关超时被提前掐断；对照路由耗时优化慢接口并对齐各级网关超时。
41. **`KxedPluginNotReady`**：插件未就绪满 1m 导致 `/readyz` 回 503，按第 1 条排查对应外部存储。
42. **`KxedFabricHelloVersionMismatched`（critical）**：跨 `HELLO_VERSION` 的新旧节点试图组网被拒满 5m；严禁混跑，立即按[回退兼容表](../README.md#回退到上一版-binary)执行全停整批替换。
43. **`KxedTopicPartialDeliveryFailing`**：超 1% 的 topic 广播因部分节点过载丢弃（持续 10m）；对照 `kxed_fabric_tell_busy_total` 与 `kxed_fabric_inbound_drop_total` 定位热点过载实例并扩容。
44. **`KxedBuildRevisionMismatch`**：同一 `job` 内多个 `kxed_build_info` 的 `revision` 并存超 30m；从看板 Build 表找出卡住或漏发的实例，推进完成或回滚发布。
45. **`KxedFabricWireShapeMismatch`**：`kxed_fabric_wire_shape_mismatch_peers` 持续 30m 大于 0（超出正常滚动窗口），说明仍有低版本实例滞留；核对 [SPEC 第 7.10 节](../../docs/SPEC.md#710-载荷编码与兼容) 并统一集群版本。
46. **`KxedTaskStorageProcessLocal`**：多节点 mesh 中 `kxed_task_storage_degraded == 1`（误用内存或本地 SQLite）；立即将 `tasks.storage.url` 切向共享数据库或 Redis（确属预期才将 `task_storage` 写入 `fabric.allow_process_local`）。
47. **`KxedTaskUnexplainedSettled`**：`kxed_task_unexplained_records_total{outcome="settled"}` 增长，任务因载荷与当前代码类型不匹配耗尽重试被判失败；查 error 日志核对版本变更并重新提交所需任务。
48. **`KxedTaskStorageClockJumped`**：`kxed_task_storage_clock_jump_total{direction}` 检测到存储时钟与本机单调时钟跳变超 1s；检查数据库主机 NTP 同步及主从切换机器间的时钟一致性。
49. **`KxedSecurityRateBackendFailing`（critical）**：`kxed_security_reject_total{reason="rate_backend"}` 连续 5m 增长，受保护公开路由全部回 `503`（即使 Redis `/readyz` 仍为绿）；排查限流 Redis 延迟、`security.rate_limit.backend_timeout` 或进程内低频档计数表打满。
50. **`KxedPresenceAdmissionSaturated`**：`kxed_presence_admission_reject_total` 连续 10m 拒单（单实例上限 262144 条路由或 64MiB uid）；对照 `kxed_presence_uids` 与 `kxed_presence_uid_bytes` 排查超长 uid 或断连未释放泄漏。
51. **`KxedListenerFailed`**：`kxed_listener_error_total{protocol}` 捕获 EMFILE/ENFILE/ENOBUFS 等套接字错误（日志 `listener I/O failed; retrying after backoff`）；调高 `LimitNOFILE` 并排查句柄泄漏。
52. **`KxedLivecellUploadStoreProcessLocal`**：集群模式下 `kxed_livecell_upload_store_degraded == 1`；将上传改为共享存储并在 handler 标注 `UploadLocality::Shared`（见 [`LIVECELL.md`](../../crates/livecell/docs/LIVECELL.md)）。
53. **`KxedSessionStoreProcessLocal` / `KxedCacheProcessLocal`**：运行期入网节点 `kxed_session_store_degraded` 或 `kxed_cache_degraded` 为 `1`；改配共享 `redis`（或数据库 session），确属预期时列入 `fabric.allow_process_local`。
54. **`KxedSecurityRateLimitProcessLocal`**：集群节点 `kxed_security_rate_limit_process_local_clustered == 1`，单客户端可获 N 倍限流额度；启用 `security-redis` 并设 `security.rate_limit.backend = "redis"`，或对预期无 Redis 的拓扑配置 silence。
55. **`KxedEventDurableSkipped`**：`kxed_event_durable_skip_total{name}` 增长，存在绕过 facade 直接调底层 `EventService::emit` 导致跳过持久订阅者的代码；改为调用 `ctx.emit(event).await` 并从业务表补发遗漏副作用。
56. **`KxedTaskUnregisteredNameStuck`**：`kxed_task_unregistered_name_records` 大于 0，存储中滞留已改名或删掉的未完成任务；在新声明补充 `aliases` 认领，或确认废弃后取消记录。
57. **`KxedHttpGrpcStreamDrainCancelled`**：停机排空耗尽时强制取消了未结束的流式 gRPC（`kxed_http_grpc_stream_drain_cancel_total`）；让客户端收到 GOAWAY 及时重连，或适当延长停机宽限期。
58. **`KxedLogLineDropped`**：stdout 缓冲（默认 8192 行）写满丢弃日志（`kxed_log_line_drop_total`）；排查容器日志采集器阻塞、宿主机慢盘或调收敛 `RUST_LOG` 级别。
59. **`KxedFlyLoginLimitSaturated`**：`kxed_fly_login_limit_saturation_total` 捕获账户或 2FA 尝试撞满限额；查询 `fly_login_limits` 与 `fly_users.challenge_failures`，在边缘网关按网段限流并要求高频撞库账户重置密码。
60. **`KxedTaskCronReconcileRetired`**：启动对账自动取消了当前构建未声明的命名 Cron（`kxed_task_cron_reconcile_retire_total`）；若属误撤，检查是否遗留了过高的 `tasks.cron.generation` 覆盖变量，删掉后重启新构建实例恢复。
61. **`KxedTaskCronReconcileFailed`**：启动 Cron 对账重试耗尽失败（`kxed_task_cron_reconcile_failure_total`）；恢复 Task 存储后等待下个租期自动重试，急需停用的旧计划可经 `TaskService::cron_schedules` 与 `lookup_cron` 手动 `cancel`。
62. **`KxedTaskDeadLettered`**：`kxed_task_terminal_total{state="dead"}` 增长（含名为 `kxed.event.durable` 的持久事件投递）；列出死信核对失败码（见 [EVENT 第 1 节](../../crates/runtime/docs/EVENT.md#1-发布与投递)），修复后 `requeue_dead` 重放或 `purge_dead` 清理。
63. **`KxedDatabasePoolNearLimit`**：`kxed_database_pool_connections{state="in_use"}` 连续 10m 达 `kxed_database_pool_connection_limit` 的 90%；结合 `kxed_database_query_duration_seconds` 优化慢事务并扩容连接池。
64. **`KxedDatabaseQueryLatencyHigh`**：某类 `operation` 平均 SQL 耗时连续 10m 超 1s；配置 `database.slow_statement_threshold` 输出慢查询（target `sqlx::query`），补齐索引或排查锁等待。
65. **`KxedTaskQueueWaitHigh`**：`kxed_task_queue_wait_seconds` p95 连续 10m 超 60s；用 `task queue list` 检查是否暂停，对照 `kxed_task_running_items` 执行 `./app task queue update <queue> --concurrency <n>` 临时提并发（事后 `--reset-concurrency`），或拆分慢队列、扩容 worker。
66. **`KxedTaskReadyBacklogGrowing`**：单节点内存待执行队列 `kxed_task_ready_items` 30m 未清空且持续 15m 增长（共享库未领取积压另用 `task list` 查看，见 [`examples/task-queues`](../../examples/task-queues/README.md#积压告警)）；对照 `kxed_task_duration_seconds{name}` 优化慢任务或扩容实例。
67. **`KxedTaskForeignFormatReleased`**：`kxed_task_unexplained_records_total{outcome="foreign_format"}` 增长；整批替换完成后若仍报警，执行 `./app task list --foreign-format` 核实，确认无对应版本节点后用 `./app task cancel --foreign-format --force` 清理（见 [回退到上一版 binary](../README.md#回退到上一版-binary)）。
68. **`KxedAuthLoginLimitSaturated`**：`kxed_auth_login_limit_saturation_total` 捕获 `AuthPlugin` 登录或 2FA 额度打满；按 warn 日志中的 `user` 运行 `auth user show --id <id>` 核查，在网关侧按 IPv4 段或 IPv6 `/48` 封禁异常源。
69. **`KxedFabricClusterConsistentMismatched`**：`kxed_fabric_cluster_consistent_mismatch_total` 持续 15m 增长，集群内节点的 `app.key`、`tasks.storage.namespace` 或放置参数不一致；在各实例运行 `config check` 比对 `cluster_consistent` 摘要并重新对齐部署（见 [集群一致键](../../docs/CONFIGURATION.md#集群一致键)）。

## 持续时间与静默边界

过载与依赖类告警内置了平滑窗口过滤瞬时毛刺，超出单次发布窗口仍未恢复即为真实故障，严禁长期挂 silence 掩盖：

| 告警名称 | 触发窗口 | 级别 |
| --- | --- | --- |
| `KxedHttpAdmissionSaturated`、`KxedUdpHandlerSaturated`、`KxedPresenceAdmissionSaturated`、`KxedResidentMailboxSaturated`、`KxedResidentTimeoutRatioHigh`、`KxedSecurityRateLimitSustained`、`KxedDatabasePoolSaturated`、`KxedDatabaseReleaseCheckFailing`、`KxedDatabasePoolNearLimit`、`KxedDatabaseQueryLatencyHigh`、`KxedSearchSyncLagHigh`、`KxedSearchSyncRelayStalled`、`KxedLivecellAdmissionSaturated`、`KxedLivecellUploadFailing` | `for: 10m` | warning |
| `KxedResidentTickStuck`、`KxedEventHandlerStuck` | 10m 统计窗 + `for: 5m` | warning |
| `KxedSearchSyncStatusStalled`、`KxedLivecellUploadStoreProcessLocal`、`KxedSessionStoreProcessLocal`、`KxedCacheProcessLocal`、`KxedSecurityRateLimitProcessLocal` | `for: 5m` | warning |
| `KxedAuthSessionStoreFailing`、`KxedSecurityRateBackendFailing` | `for: 5m` | critical |
| `KxedSearchDeadLettered`、`KxedFabricMeshTickStalled`、`KxedLivecellUploadDiscardFailed`、`KxedListenerFailed` | 无 `for`（近 10m 出现一次即触发） | warning |
| `KxedFlyLoginLimitSaturated`、`KxedAuthLoginLimitSaturated` | 无 `for`（近 5m 出现一次即触发） | warning |
| `KxedResidentDeactivateForced` | 无 `for`（近 10m 出现一次即触发，停机阶段另查退出码，见 [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)） | critical |

变更窗口内的告警静默（silence）与抑制（inhibit）规范：

- **计划内缩容与滚动发布**：缩容窗口仅允许 silence `KxedFabricLiveNodesDeclined` 与 `KxedPlacementDegraded`；**严禁** silence readiness、`KxedPlacementUnavailable`、`KxedPlacementNeverPrimed`、`KxedPlacementFenceSkewed`、`KxedResidentDeactivateForced`、丢包或 panic。
- **高水位节点数复位**：`KxedPlacementQuorumUndersized` 基于本进程历史峰值 `kxed_fabric_peak_live_nodes` 判定；正常 SIGTERM 广播 Departing 会自动回落峰值，若因崩溃、SIGKILL 或分区残留旧峰值，确认规模稳定后滚动重启实例或由应用调用 `Running::reset_fabric_peak_live_nodes()` 复位。
- **PSK 轮换窗口**：整批切换不同 PSK 期间出现 `KxedFabricGossipAuthRejected`、`KxedFabricLiveNodesDeclined`、`KxedFabricSessionMismatch` 与 `KxedPlacementDegraded{reason="quorum"}` 属预期现象，切换完毕后 5 分钟内自动恢复（见 [`SECURITY.md`](../../SECURITY.md)）。
- **重复告警抑制**：可在 Alertmanager 配置 `inhibit_rules`，在同 `job`、`instance` 上用 `KxedHttp5xxRatioCritical` 抑制 `KxedHttp5xxRatioHigh`；`KxedPluginNotReady` 与 `KxedNotReady` 同时触发时直接修复前者即可。

## 经 OpenTelemetry Collector 汇入

启用 `otel` 编译特性并保持默认 `telemetry.metrics.enabled = true` 时，进程按 `telemetry.metrics.interval` 将 `/metrics` 同名同标签的全部 `kxed_*`、业务指标及两项 HTTP semconv 指标经 OTLP/HTTP 推送至 Collector `/v1/metrics`（此时切勿再对同一批实例开 prometheus receiver 抓取，以免序列翻倍）。OTLP Resource 自动携带 `service.name` 与 `service.instance.id`（优先读取环境变量 `OTEL_RESOURCE_ATTRIBUTES` 中的 `service.instance.id`，未显式指定时自动生成进程级稳定 UUID v4），确保多副本同名进程满足 OpenTelemetry Single Writer 规范、各自落在独立时间序列上：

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

## Dashboard

[`grafana-kxed.json`](grafana-kxed.json) 提供与告警规则同源表达式的 Grafana 看板，包含 **Build 与 Readiness**、**HTTP 与 Task**、**Database** 以及 **Fabric / Placement / Resident / Event / topic** 四大类共八个面板分区（插件自有指标按需另建面板，`tests/deploy/container-smoke.sh` 自动校验看板引用的每个框架指标真实存在）。

导入步骤：在 Grafana 打开 `Dashboards -> New -> Import` 上传 [`grafana-kxed.json`](grafana-kxed.json)，将数据源输入 `DS_PROMETHEUS` 绑定到抓取 kxed 的 Prometheus 实例即可通过顶部的 `job` 与 `instance` 变量筛选查看。
