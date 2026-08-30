# Prometheus 监控

[`prometheus-rules.yaml`](prometheus-rules.yaml) 是标准 Prometheus rule file，覆盖 readiness、成员下降、full-mesh session 不一致、Busy 比、inbound drop 和业务 task panic。CI 使用固定 digest 的 Prometheus 3.14.0 `promtool` 验证；安装前还要使用与生产 Prometheus 相同版本验证并加载：

```bash
promtool check rules deploy/observability/prometheus-rules.yaml
promtool test rules deploy/observability/prometheus-rules.test.yaml
```

EC2 上由主机 Prometheus agent 或受控 sidecar 抓取 `http://127.0.0.1:8080/metrics`。NGINX 和 Caddy 的公网入口对 `/metrics` 返回 404。

Kubernetes workload 为每个 Pod 声明 `prometheus.io/scrape=true`、`prometheus.io/port=8080` 和 `prometheus.io/path=/metrics`。Prometheus 的 Pod discovery 必须按这些注解保留 target，不能只抓 `kxed-http` Service，因为 split preset 的该 Service 只选择 public Pod，而 background Pod 也有 Job、Cron 和 Fabric 指标。Gateway API 和 Ingress 的公网 route 不匹配 `/metrics`；抓取器从集群内直接访问 Pod。

抓取结果必须保留 `namespace`、`pod` 和 `app.kubernetes.io/component` 标签，并把唯一 Pod 名纳入 `instance`。Prometheus 是否自动解释注解取决于安装方式；没有 annotation discovery 的发行版必须在现有 scrape configuration 或 PodMonitor 中显式实现同一筛选和端口路径，不能假定注解本身会启动抓取。

Prometheus 必须为每个 scrape target 保留唯一 `instance`，并让同一部署共享 `job`。`KxedFabricBusyRatioHigh` 按 `job` 聚合；其余规则按 target series 判断。计划内缩容会满足 live-node decline 表达式，发布系统必须在 drain 窗口 silence `KxedLiveNodesDeclined`，但不能 silence readiness、drop 或 panic。

告警处理顺序：

1. `KxedNotReady`：确认入口已摘除实例，查看 runtime task failure、32 节点上限和退出状态。
2. `KxedMeshSessionMismatch` 或 `KxedLiveNodesDeclined`：检查 `KXED__FABRIC__CLUSTER__ADVERTISE`、`KXED__FABRIC__GOSSIP__ADVERTISE`、seed DNS、Security Group 和 NetworkPolicy。
3. `KxedFabricBusyRatioHigh` 或 `KxedFabricInboundDrop`：检查 `kxed_task_ready_items`、`kxed_fabric_credit`、连接 fan-out 和 workload 放大；业务按 at-most-once 合同执行补偿。
4. `KxedRuntimePanic`：按无 payload 的结构化日志定位 kind 和 handler，确认幂等键和业务状态后重放。
