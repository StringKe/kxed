# Prometheus 监控

[`prometheus-rules.yaml`](prometheus-rules.yaml) 是标准 Prometheus rule file，共十二条告警：readiness、成员下降、full-mesh session 不一致、Busy 比、inbound drop、业务 task panic、Livewire 转发失败率、foreign settle、gossip 认证拒绝、quorum 欠配、放置面不可用与放置面 degraded。CI 使用固定 digest 的 Prometheus 3.14.0 `promtool` 验证；安装前还要使用与生产 Prometheus 相同版本验证并加载：

```bash
promtool check rules deploy/observability/prometheus-rules.yaml
promtool test rules deploy/observability/prometheus-rules.test.yaml
```

EC2 上由主机 Prometheus agent 或受控 sidecar 抓取 loopback metrics：`app` 与 N=1 preset 用 `http://127.0.0.1:8080/metrics`，三个拆分角色 preset 把运维面移到 `http://127.0.0.1:9090/metrics`。NGINX 和 Caddy 的公网入口对 `/metrics` 返回 404。

Kubernetes workload 为每个 Pod 声明 `prometheus.io/scrape=true` 和 `prometheus.io/path=/metrics`；`app` 与 `rollback` overlay 的 `prometheus.io/port` 是 `8080`，`split` overlay 是运维端口 `9090`。Prometheus 的 Pod discovery 必须按这些注解保留 target，不能只抓 `kxed-http` Service，因为 split preset 的该 Service 只选择 public Pod，而 background Pod 也有 Task、Cron 和 Fabric 指标。Gateway API 和 Ingress 的公网 route 不匹配 `/metrics`；抓取器从集群内直接访问 Pod。

抓取结果必须保留 `namespace`、`pod` 和 `app.kubernetes.io/component` 标签，并把唯一 Pod 名纳入 `instance`。Prometheus 是否自动解释注解取决于安装方式；没有 annotation discovery 的发行版必须在现有 scrape configuration 或 PodMonitor 中显式实现同一筛选和端口路径，不能假定注解本身会启动抓取。

Prometheus 必须为每个 scrape target 保留唯一 `instance`，并让同一部署共享 `job`。`KxedFabricBusyRatioHigh` 按 `job` 聚合；其余规则按 target series 判断。计划内缩容会满足 live-node decline 表达式，发布系统必须在 drain 窗口 silence `KxedLiveNodesDeclined`，但不能 silence readiness、drop 或 panic。

告警处理顺序：

1. `KxedNotReady`：确认入口已摘除实例，查看 runtime task failure、32 节点上限和退出状态。
2. `KxedMeshSessionMismatch` 或 `KxedLiveNodesDeclined`：检查 `KXED__FABRIC__CLUSTER__ADVERTISE`、`KXED__FABRIC__GOSSIP__ADVERTISE`、seed DNS、Security Group 和 NetworkPolicy。
3. `KxedFabricBusyRatioHigh` 或 `KxedFabricInboundDrop`：检查 `kxed_task_ready_items`、`kxed_fabric_credit`、连接 fan-out 和 workload 放大；业务按 at-most-once 合同执行补偿。
4. `KxedRuntimePanic`：按无 payload 的结构化日志定位 kind 和 handler，确认幂等键和业务状态后重放。
5. `KxedLivewireForwardFailureHigh`：检查 owner 节点存活、mesh session 与 `livewire.forward` 的并发闸和限流预算。
6. `KxedFabricForeignSettle`：非本 session 登记的 Reply、Reject 或 AckBatch 被丢弃，按协议违规或伪造结算处理，定位发出方。
7. `KxedFabricGossipAuthReject`：配置了 `fabric.psk` 却有成员发出未认证 kv。先排除 PSK 轮换窗口，再排查 gossip 端口上的未授权进程。
8. `KxedPlacementQuorumUndersized`：`fabric.placement.quorum` 不是活节点数的多数派，对称分区可产生双 owner。按实际副本数把 quorum 提到 `N/2 + 1`。
9. `KxedPlacementUnavailable` 或 `KxedPlacementDegraded`：本进程的 Resident 调用全部返回 `Unavailable`，HRW Cron 停止创建 occurrence。按 `reason` 标签分流：`quorum` 查 gossip 收敛、PSK 一致与副本数，`empty` 查是否还有成员同时具备 resident hosting 与 `tasks.execution`，`over_limit` 查是否超过 32 节点上限。

`KxedPlacementDegraded` 会在计划内滚动更新期间短暂成立，`for: 2m` 已经覆盖正常收敛；发布窗口内可以 silence 它，但不能 silence `KxedPlacementUnavailable`。

PSK 轮换窗口内成立的是 `KxedFabricGossipAuthReject`、`KxedLiveNodesDeclined`、`KxedMeshSessionMismatch` 与 `KxedPlacementDegraded{reason="quorum"}`：持不同密钥的两组进程互相不可见，两个半区都达不到多数派。`KxedPlacementQuorumUndersized` 不会因此成立，它只比较配置 quorum 与本进程观察到的活节点数，节点数下降只会让表达式更难成立。轮换按整批替换执行，见 [`SECURITY.md`](../../SECURITY.md)。
