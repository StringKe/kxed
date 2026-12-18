# Kubernetes 部署

部署 [full-backend](../../examples/full-backend/README.md) 时，只选一个最终 overlay。自有应用使用 `template` 并按[改造清单](../PACKAGING.md#改造清单)增加插件配置。

开始前确认 `kubectl config current-context` 指向目标集群。准备共享任务库、Redis、业务数据库、镜像仓库摘要以及可执行 NetworkPolicy 的网络插件。生产环境还要准备 TLS 入口。

[固定镜像](#构建-image) · [配置凭据并部署](#选择一个最终-overlay) · [滚动升级](#副本数hpa-与滚动) · [缩回单实例](#回到-n1) · [验证](#验证)

| 目录 / Overlay | 负载组成 | 公网入口 | 适用场景 |
| --- | --- | --- | --- |
| `template` | 3 副本通用基座（无插件配置） | ClusterIP | 自有应用引用并叠加自有 component（需配共享 Redis 或扩充 `KXED__FABRIC__ALLOW_PROCESS_LOCAL`，注册 `SecurityPlugin` 必填 `security.trusted_proxy.policy`） |
| `app` / `split` | `template` + `full-backend`（3 副本或 2+2 拆分） | ClusterIP / LoadBalancer L4 | 集群内访问或自定义前置网关 |
| `gateway-api/app` · `gateway-api/split` | 对应负载 + Gateway API 路由 | Envoy Gateway（HTTP/WS/TCP/UDP） | 标准 Gateway API 全协议统一接入 |
| `ingress/app` · `ingress/split` | 对应负载 + Traefik Ingress + L4 Service | Traefik（HTTP/WS）+ LoadBalancer（TCP/UDP） | Ingress 控制器加四层直达 Service 接入 |
| `rollback/app` · `rollback/gateway-api` · `rollback/ingress` | 单副本 `app`（空 seeds） | 与原入口匹配 | 首日 N=1 上线，或从多副本安全缩回 N=1（`split` 先经 `rollback/stage-app` 过渡） |

## 构建 image

在仓库根目录构建本地测试镜像并导入 `kind` 集群：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
kind load docker-image kxed-full-backend:local
```

生产环境必须先推送镜像到受控仓库，拿到 `@sha256:` digest 后用独立 Kustomize CLI 写入所选 overlay 并提交到发布分支（禁止在集群上直接 `kubectl set image` 或使用不带 `@sha256:` 的 tag）：

```bash
: "${KXED_IMAGE_REPOSITORY:?set the production image repository}"
: "${KXED_IMAGE_DIGEST:?set the registry sha256 digest}"
digest_hex="${KXED_IMAGE_DIGEST#sha256:}"
test "$digest_hex" != "$KXED_IMAGE_DIGEST"
test "$(printf '%s' "$digest_hex" | wc -c | tr -d ' ')" = 64
case "$digest_hex" in *[!0-9a-f]*) exit 1 ;; esac

selected_overlay=deploy/k8s/gateway-api/app
(
  cd "$selected_overlay"
  kustomize edit set image \
    "kxed-full-backend=$KXED_IMAGE_REPOSITORY@$KXED_IMAGE_DIGEST"
)
kubectl kustomize "$selected_overlay" | grep 'image: .*@sha256:'
```

`App::cron` 默认按构建时间确定代次。若设置 `SOURCE_DATE_EPOCH` 或要恢复旧版 Cron，按[回退表](../RECOVERY.md#回退到上一版-binary)处理 `KXED__TASKS__CRON__GENERATION`。

## 选择一个最终 overlay

### 准备三项 Secret

首次部署时为 `kxed` 命名空间创建以下 Secret。凭据目录只允许受信任用户读取。后续部署复用原有主密钥和 PSK，换密钥按轮换流程执行。

本机测试可用 `cargo xtask kustomize-prepare <context>` 准备数据库和随机凭据，仅限 `kind-kxed-runtime`、`kind-kxed-ingress-runtime`、`kind-kxed-rolling`。

```bash
umask 077
# 1. 创建命名空间与共享 Task 存储 Secret（严禁用单 Pod 临时目录或本地 SQLite）
: "${TASK_URL_FILE:?set the protected file containing the shared Task database URL}"
kubectl create namespace kxed --dry-run=client -o yaml | kubectl apply -f -
kubectl -n kxed create secret generic kxed-task-storage \
  --from-file=url="$TASK_URL_FILE"

# 2. 创建生产资源 overlay Secret（文件结构参考 examples/full-backend/config/environments/external）
: "${RESOURCE_CONFIG_DIR:?set the protected directory containing external resource TOML files}"
[ -e "$RESOURCE_CONFIG_DIR/app.toml" ] \
  || printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > "$RESOURCE_CONFIG_DIR/app.toml"
kubectl -n kxed create secret generic kxed-resources \
  --from-file=app.toml="$RESOURCE_CONFIG_DIR/app.toml" \
  --from-file=database.toml="$RESOURCE_CONFIG_DIR/database.toml" \
  --from-file=redis.toml="$RESOURCE_CONFIG_DIR/redis.toml" \
  --from-file=session.toml="$RESOURCE_CONFIG_DIR/session.toml" \
  --from-file=auth.toml="$RESOURCE_CONFIG_DIR/auth.toml"

# 3. 创建 Fabric 集群预共享密钥 Secret（必选，缺失会停在 CreateContainerConfigError）
openssl rand -hex 32 | tr -d '\n' | kubectl -n kxed create secret generic kxed-fabric \
  --from-file=psk=/dev/stdin
```

### 应用前检查

`cargo xtask kustomize-contract` 校验清单。若 Pod 卡在 `CreateContainerConfigError`，先用 `kubectl -n kxed describe pod "$pod_name"` 核对 Secret 名称和键。

| 项目 | 要求 |
| --- | --- |
| 配置挂载 | `kxed-resources` 独占 `/etc/kxed/environments/production`。不要覆盖 `/etc/kxed`、改 `KXED_CONFIG_DIR` 或用 `envFrom` 引入 ConfigMap |
| 密钥 | 不写 ConfigMap。`KXED_CREDENTIALS_KEY`、JWT、应用密钥、Cookie 密钥、`KXED__FABRIC__PSK` 与 `KXED__FABRIC__PSK_ACCEPT` 用 `secretKeyRef` |
| 存储 | 在 `database.toml` 指定连接池大小，覆盖基础配置的 SQLite 单连接默认值。`kxed-task-storage` 使用全体副本共享的 URL |
| 登录 | 各节点使用同一 [`app.toml`](../../crates/core/src/crypto/README.md#轮换) 和 [`auth.toml`](../../examples/full-backend/README.md#安全边界)。`KXED__SESSION__COOKIE__SECURE=true` 要求入口提供 HTTPS |
| 成员发现 | downward API 注入 `KXED__FABRIC__POD_IP`。`kxed-mesh` 用 `publishNotReadyAddresses: true` 使 Pod 在就绪前发现对端。按[三阶段轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换)调整 PSK |
| 来源地址 | 直连用 `peer`，代理用 `forwarded_headers`。前置 L4 LB 保留源 IP，`KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` 换成真实 Pod 网段，见[代理设置](../README.md#来源地址与限流) |
| 入口放行 | 网关命名空间打 `kxed.io/http-ingress=true` 标签，否则 8080 超时。`hostNetwork` 控制器改用节点 `ipBlock` |

### 应用所选清单

带公网入口时先按 [Gateway API](#gateway-apihttpwebsockettcp-和-udp) 或 [Ingress](#ingresshttp-和-websocketl4-用-service) 安装控制器。`selected_overlay` 对应上表的一行，例如 `deploy/k8s/gateway-api/app`。不要叠加多个最终目录。

```bash
: "${selected_overlay:?请选择一个已固定镜像的 overlay}"
kubectl apply -k "$selected_overlay"
kubectl -n kxed get deployments,pods
```

等待各 Deployment 达到预期就绪副本数。若 Pod 启动后反复重启，先检查[探针和启动预算](#capability-配置和生命周期)。

```mermaid
flowchart LR
    pub_in["Gateway / Ingress (ns: kxed.io/http-ingress=true)"] -- "HTTP / WS -> 8080" --> app_port["Pod 业务端口 8080 / 9443 / 9444 (探针与 /metrics 回 404)"]
    l4_in["LoadBalancer Service"] -- "TCP / UDP -> 9443 / 9444" --> app_port
    kubelet["节点 Kubelet"] -- "/healthz · /readyz -> 9090" --> mgmt_port["Pod 运维端口 9090 (无 Service / Route 暴露)"]
    prom["Prometheus (ns: kxed.io/metrics-scraper=true)"] -- "Pod Discovery /metrics -> 9090" --> mgmt_port
```

运维端口与网络策略（NetworkPolicy）清单：

- **监控抓取放行**：全套 overlay 设 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090` 并声明 `prometheus.io/*` Pod 注解，公网路由严禁暴露探针与 `/metrics`；部署前为监控命名空间打标 `kubectl label namespace <monitoring> kxed.io/metrics-scraper=true` 放行 `9090` 入站（见 [`deploy/observability`](../observability/README.md)）。
- **出站白名单（`kxed-egress`）**：默认拒绝所有未声明出站，仅放行下表三类目标（生产 overlay 应将数据库与 Redis 的 `to` 收窄至真实地址，使用外部搜索、对象存储或 OTLP 时按需补规则）：

| 出站目标 | 协议与端口 | 默认放行范围 | 阻断时的故障现象 |
| --- | --- | --- | --- |
| 集群 DNS | UDP / TCP `53` | `kube-system` 命名空间 | seed 域名解析失败，mesh 无法收敛 |
| Fabric 集群通信 | TCP `7900`、UDP `7901` | 同 namespace 且同 `app.kubernetes.io/name` 的 Pod | mesh 无法组网，放置面进入 degraded |
| 数据库与 Redis | TCP `5432`、`3306`、`4000`、`6379` | 任意地址（生产应收窄 IP 段） | 启动阶段存储连接超时失败 |

清单默认监听明文 `80/tcp` 且不含 TLS 私钥，生产环境须在外部 LoadBalancer、Gateway/Ingress 或业务协议层终止 TLS。

## Gateway API：HTTP、WebSocket、TCP 和 UDP

`gateway-api` 固定兼容 Gateway API `v1.6.1`（Standard Channel `HTTPRoute`、`TCPRoute`、`UDPRoute`）与 Envoy Gateway `v1.9.0`（`GatewayClass/kxed-envoy`），附带两条关键连接策略：

- **`ClientTrafficPolicy/kxed-client-keepalive`**：开启下游 TCP keepalive（空闲 30s、间隔 10s、3 次），检出静默断连客户端（Envoy `tcp_proxy` 默认 1 小时无数据断连，超长空闲连接需业务协议发心跳）。
- **`BackendTrafficPolicy/kxed-backend-idle`**：将 Envoy 到 Pod 的 HTTP 空闲上限设为 `20s`（短于应用 30s 读头超时，防止复用正在关闭的连接触发 `503 UC`）。

严格按「CRD -> Envoy Gateway 控制器 -> 命名空间打标 -> 应用 overlay」顺序安装：

```bash
kubectl apply -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.1/standard-install.yaml
kubectl apply --server-side -f https://github.com/envoyproxy/gateway/releases/download/v1.9.0/envoy-gateway-crds.yaml
helm install eg oci://docker.io/envoyproxy/gateway-helm \
  --version v1.9.0 \
  --namespace envoy-gateway-system \
  --create-namespace \
  --set crds.enabled=false
kubectl label namespace envoy-gateway-system kxed.io/http-ingress=true
kubectl apply -k "${selected_overlay:?请选择已固定镜像的 gateway-api 目录}"
kubectl wait --for=condition=Accepted gatewayclass/kxed-envoy --timeout=120s
```

核对 Gateway 已就绪且三条 Route 的 `Accepted` 与 `ResolvedRefs` 均为 `True`（参考 [Gateway API 入门](https://gateway-api.sigs.k8s.io/guides/getting-started/introduction/)、[Envoy Gateway 安装](https://gateway.envoyproxy.io/latest/install/install-yaml/) 及 [HTTPRoute](https://gateway-api.sigs.k8s.io/reference/api-types/httproute/)、[TCPRoute](https://gateway-api.sigs.k8s.io/guides/user-guides/tcp/)、[UDPRoute](https://gateway-api.sigs.k8s.io/guides/user-guides/udp/) 文档）：

```bash
kubectl -n kxed wait --for=condition=Programmed gateway/kxed --timeout=120s
kubectl -n kxed get httproute,tcproute,udproute -o wide
kubectl -n kxed get httproute kxed-http -o jsonpath='{.status.parents[*].conditions}'
kubectl -n kxed get tcproute kxed-tcp -o jsonpath='{.status.parents[*].conditions}'
kubectl -n kxed get udproute kxed-udp -o jsonpath='{.status.parents[*].conditions}'
```

本机单节点 `kind` 无 LoadBalancer IP（顶层 `Programmed` 停在 `AddressNotAssigned`，经 NodePort 验证数据面），可直接运行 `cargo xtask k8s-runtime gateway` 自动完成集群拉起、`gateway-api/app`、`gateway-api/split`、NetworkPolicy 标签摘除阻断与两阶段 N=1 回滚全链路测试。

## Ingress：HTTP 和 WebSocket，L4 用 Service

Ingress 只转发 HTTP 和 WebSocket 到 `kxed-http` 的允许路径。TCP、UDP 由独立的 `LoadBalancer` Service 接入。检查 `kxed-tcp`、`kxed-udp` 各自的 `status.loadBalancer.ingress`。

清单选择 `spec.ingressClassName: traefik`。更换控制器时，逐项验证下表行为。

| 网关能力 | Traefik 资源配置 | 作用与实测行为 |
| --- | --- | --- |
| 单客户端并发上限 256 | `Middleware/kxed-client-limit`（`inFlightReq.amount: 256`，`sourceCriterion.ipStrategy: {}`） | 接管被豁免 Pod 网段后的单源限制，同源第 257 个 `/ws` 升级回 429，不影响其他路径 |
| 上游空闲连接上限 20 秒 | `ServersTransport/kxed-upstream`（`forwardingTimeouts.idleConnTimeout: 20s`） | 先于应用的 30 秒读头时限回收空闲连接，降低复用已关闭连接的风险 |
| WebSocket 与请求体 | 不挂载缓冲和重试中间件 | 服务端定期 Ping。请求体上限由应用的 `server.http.max_body_bytes` 控制，默认 2 MiB |

本机 `kind` 验证固定使用 Traefik Helm chart `42.4.2`（Traefik `v3.7.19`），执行 `cargo xtask k8s-runtime ingress`（镜像源异常时加前缀 `KXED_SERVICES_REGISTRY=` 直连 Docker Hub）会自动按下列参数安装控制器并跑通全套准入、200s 静置保活与回滚测试（`api.insecure=true` 仅供测试脚本核对 CRD 挂载，生产严禁开启）：

```bash
helm install traefik traefik --repo https://traefik.github.io/charts --version 42.4.2 \
  --namespace traefik --create-namespace \
  --set service.spec.type=NodePort \
  --set providers.kubernetesIngress.publishedService.enabled=false \
  --set "providers.kubernetesIngress.ingressEndpoint.ip=${kind_node_ip:?请设置 kind 节点地址}" \
  --set api.insecure=true
kubectl label namespace traefik kxed.io/http-ingress=true
```

安装控制器后，回到[应用清单](#应用所选清单)，选择对应 `ingress` 目录。

## Capability 配置和生命周期

| Workload | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
| --- | --- | --- | --- |
| `app` | 默认 `true` | 默认 `true` | 默认 `true` |
| `public` | `true` | `false` | `false` |
| `background` | `false` | `true` | `true` |

多副本清单将会话、缓存和限流都交给 [Redis](../../crates/plugins/docs/CACHE.md#redis-后端)，要求 `maxmemory-policy noeviction`。`KXED__FABRIC__ALLOW_PROCESS_LOCAL` 仅列出 `cache`。`public` [不承载 Resident](../README.md#split-拓扑里的-resident)。

| 阶段 | 观察与处理 |
| --- | --- |
| 启动 | `startupProbe` 每 2s 请求 `9090/healthz`，超时 2s，允许失败 30 次。调长数据库、Redis 或 Task 的 `startup_timeout` 时同步调整 `failureThreshold` |
| 存活 | `livenessProbe` 检查 `/healthz`。只有 `/readyz` 失败时，先排查依赖与成员视图 |
| 就绪 | `readinessProbe` 检查 `/readyz`。初次组网后默认再等 7.5s，期间返回 503 `resident takeover pending`。[放置](../../crates/runtime/docs/RESIDENT.md)持续降级超过 30s 也会摘流 |
| 停机 | 收到 SIGTERM 后就绪探针返回 503，默认再接收请求 5 秒。模板的 `terminationGracePeriodSeconds: 30` 包含摘流和实际退出时间。长任务先[预排空](#多实例长任务滚动发布)，额外的 `preStop` 也会消耗宽限期 |

保留非 root 用户、只读根文件系统、禁止提权、清空 Linux capabilities 与不挂载 ServiceAccount token 的设置。

### 内存上限

示例清单中的 `limits.memory: 512Mi` 仅作起点（假设各队列未同时打满），超限触发 OOMKill 后在途 Task 会在租约到期后由其他副本接管。框架各项有界内存预算（详见 [`docs/reference/LIMITS.md`](../../docs/reference/LIMITS.md#1-有界资源)）如下：

| 预算 | 配置键 | 默认上限 | 出处 |
| --- | --- | --- | --- |
| Task ready 队列 | `tasks.ready.bytes` | 64MiB | [CONFIGURATION](../../docs/reference/CONFIGURATION.md) Task 节 |
| Task 定时项 | `tasks.scheduled.bytes` | 128MiB | 同上 |
| Task 结果 | `tasks.results.bytes` | 128MiB | 同上 |
| MapReduce 子任务 payload 与结果 | `tasks.map.total_bytes` | 256MiB | 同上 |
| Resident mailbox | `residents.capacity.mailbox_bytes` | 64MiB | CONFIGURATION Resident 节 |
| Resident id | `residents.capacity.id_bytes` | 8MiB | 同上 |
| Livecell 跨节点转发暂存 | `livecell.forward.stream_budget_bytes` | 64MiB × 2 | CONFIGURATION Livecell 节 |
| HTTP 在途请求体 | `server.http.max_in_flight_body_bytes` | 64MiB，或 `max_body_bytes`、`grpc.max_message_bytes` 中更大者 | [SPEC](../../docs/reference/SPEC.md) 5.1 节 |
| WS、TCP、UDP outbound | 固定，无配置键 | 64MiB | [SPEC](../../docs/reference/SPEC.md) 连接 outbound 一节 |
| Event subscriber 队列 | 固定，无配置键 | 64MiB | SPEC Event 一节 |
| Presence route uid | 固定，无配置键 | 64MiB | SPEC Presence 一节 |
| topic key | 固定，无配置键 | 16MiB | SPEC topic 一节 |
| Fabric 本机 mailbox | 固定，无配置键 | 16MiB | SPEC 背压一节 |
| Fabric 每个远端 session 的 inbound 与 outbound | 固定，无配置键 | 各 8MiB，乘以对端数 | 同上 |

按进程启用的 capability 裁剪不涉及的行（`public` 不计 Task 四项，`background` 不计公网连接四项，调大 `max_body_bytes` 时按「并发上传数 × `max_body_bytes`」重设 `max_in_flight_body_bytes`），代入以下公式计算生产 `limits.memory`：

```text
limits.memory >= 1.25 × (R_idle + ΣB + (N - 1) × 16MiB + tasks.concurrency × W_task)
requests.memory = 压测稳态 RSS
```

| 公式项 | 含义 | 取值方法 |
| --- | --- | --- |
| `R_idle` | 空闲进程 RSS | 取基准预算 `13.5MiB` |
| `ΣB` | 角色启用能力的预算总和（不含远端 session 行） | 按上表累加；算例中 3 副本无 Livecell 的 `app` 合计 `936MiB` |
| `(N - 1) × 16MiB` | 每个远端对端读写缓冲各 8MiB | `N` 取滚动峰值 `replicas + maxSurge` |
| `tasks.concurrency × W_task` | 并发 Task handler 自身峰值工作集 | `W_task` 由业务压测得出（如 `256 × 0.25MiB = 64MiB`） |
| `1.25` | 分配器碎片余量系数 | 配合 `MALLOC_ARENA_MAX=2`（见 [`deploy/README.md`](../README.md#内存分配器)）；上述 `app` 算例约 `1307MiB` |

算出的结果高于节点可分配上限时，下调 `tasks.map.total_bytes`、`tasks.scheduled.bytes` 等可配预算或调小 `tasks.concurrency`，切勿仅按稳态 RSS 设 `limits.memory`。CPU 的 `requests` 与 `limits` 根据压测稳态负载与 p99 时延确定。

### 副本数、HPA 与滚动

清单默认不启用 HPA，因为放置 `quorum`（`expected_nodes / 2 + 1`）在进程启动时静态读取。扩缩容必须同步修改 `replicas` 与 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`；若自行配置 HPA，上下界必须同时满足以下静态滚动不变量（由 `cargo xtask kustomize-contract` 强制检查）：

| 滚动与扩缩约束 | 设定原因 |
| --- | --- |
| `2 × quorum > sum(replicas + maxSurge)` | 防止滚动或扩容峰值同时存在两组互不相交、各自满足 quorum 的子集产生双主 |
| `sum(replicas) - sum(maxUnavailable) >= quorum`（`quorum > 1`） | 防止并发滚动或缩容下限跌破 quorum 导致放置面不可用 |
| HPA 下 `fabric.placement.expected_nodes` 设为 `maxReplicas` | 保证上限规模仍为多数派（例如 quorum 3 仅允许 `minReplicas: 4, maxUnavailable: 1` 至 `maxReplicas: 5, maxSurge: 0`） |

预设滚动参数与 PDB（PodDisruptionBudget）操作规范：

- **`app`（3 副本，quorum 2）**：设 `maxUnavailable: 1, maxSurge: 0`，PDB `minAvailable: 2`。
- `split` 为 2+2 副本，quorum 3。`public` 设 `maxUnavailable: 0, maxSurge: 1`。`background` 设 `maxUnavailable: 1, maxSurge: 0`。峰值 5，下限 3。
- 两个 PDB 各保 1 副本。维护与发布错开，一次只排空一个节点。等新 Pod 就绪再继续。全员 NotReady 时先恢复依赖，保留 `IfHealthyBudget`。
- **峰值节点告警复位**：优雅退出的 Pod 会发 Departing 自动回落高水位；若发生 OOMKill 或 SIGKILL 残留 `KxedPlacementQuorumUndersized`，滚动重启或调用 `Running::reset_fabric_peak_live_nodes()` 复位（见 [`deploy/observability`](../observability/README.md)）。本机与集群滚动零损压测命令为 `cargo xtask shutdown-load` 与 `cargo xtask k8s-rolling`（判据见 [可靠性场景](../../docs/maintainers/RELIABILITY.md#停机滚动发布与新旧版本混跑)）。

### 停机升级

`HELLO_VERSION` 或 `ENVELOPE_FORMAT` 不兼容时，按[升级与回退表](../RECOVERY.md#不能滚动的升级)预约停服窗口。先摘流、排空任务。确认旧 Pod 已退出后才能启动新版本。

```bash
kubectl -n kxed scale deployment -l app.kubernetes.io/name=kxed-example-full-backend --replicas=0
kubectl -n kxed wait --for=delete pod -l app.kubernetes.io/name=kxed-example-full-backend --timeout=60s &&
  kubectl apply -k "$selected_overlay"
```

持久 Task、定时项、Cron 与 MapReduce 状态均落库保存，Pod 重建或超时后由其他实例按租约至少一次接管；业务副作用须幂等，跨业务库与 Task 的原子提交使用 outbox。

### 多实例长任务滚动发布

任务可能运行超过 30s 时，在 `split` 的后台进程使用[检查点与交还](../../docs/guide/10-tasks.md#断点续跑与滚动交还)。

1. 确认有其他已就绪的执行节点。仅在上面的 quorum 约束允许时，才改为 `maxSurge: 1` 与 `maxUnavailable: 0`。
2. 选定 `old_pod`，通过内网发送 `POST /drain/tasks`。停止领取新任务后，`ctx.drain_token()` 唤醒处理函数，`ctx.yield_for_handoff(&state).await` 保存检查点并释放租约。
3. 重复运行 GET，直到 `draining` 为 `true` 且 `in_flight` 为 0，再发送 SIGTERM。管理端口不得经公网 Service 或 Route 暴露。

发布中断时，在旧 Pod 收到停机信号前用 `DELETE /drain/tasks` 恢复领取任务。确认返回 200 且 `draining` 为 `false`。收到 409 时按[滚动发布恢复步骤](../../docs/how-to/SCALING.md#多实例长任务滚动发布)处理。

先把 `old_pod` 设为待退的后台 Pod 名。下面使用 Pod 内的应用命令，指定同一 Pod 的回环地址，避免 Service 把查询转到其他副本。

```bash
app=/usr/local/bin/kxed-example-full-backend
kubectl -n kxed exec "$old_pod" -- "$app" drain --status --addr 127.0.0.1:9090
kubectl -n kxed exec "$old_pod" -- "$app" drain --wait --timeout 30s --addr 127.0.0.1:9090
kubectl -n kxed exec "$old_pod" -- "$app" drain --status --addr 127.0.0.1:9090
```

等待超时后不要直接删除 Pod。先核对任务检查点、在途插件批次和可接手的副本。`--resume --allow-shutting-down` 可使清理脚本容忍已停机中的实例，退出码为零仍须另行验收替补实例的就绪状态。

## 副本分散与成员身份

为防止单节点宕机同时损失多个副本跌破 quorum，所有多副本 Deployment 均配置两条带 `matchLabelKeys: [pod-template-hash]` 的 `topologySpreadConstraints`：按 `kubernetes.io/hostname` 设 `maxSkew: 1` 与 `DoNotSchedule` 强制跨节点打散，按 `topology.kubernetes.io/zone` 设 `ScheduleAnyway` 尽量跨可用区分布。

各 Deployment 仅声明 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`（`app` 为 `3`，`split` 为 `4`，`rollback` 为 `1`），禁止手写 `KXED__FABRIC__PLACEMENT__QUORUM`；同时不写静态 `fabric.node_id` 与 `fabric.generation`，Pod 每次重建生成新身份，`kxed_placement_unstable_identity` 指标为 `1` 属正常现象。

## 回到 N=1

```mermaid
flowchart LR
    term["旧 Pod 收到 SIGTERM"] --> ready503["/readyz 立即回 503 (draining) 触发 EndpointSlice 摘流"]
    ready503 --> grace["等待 drain_delay (5s) 后排空连接与插件并观察宽限期"]
    s1["阶段 1: apply rollback/stage-app 拉起单副本 app Pod"] --> s2["等待新 app Pod ready (不影响现有 split 流量)"]
    s2 --> s3["阶段 2: apply 最终 rollback overlay 切换 Service selector"]
    s3 --> s4["核对 EndpointSlice 仅含新 app Pod 后删除 public 与 background"]
```

缩回 N=1 仅将负载收敛为单副本 `app` 并清空 `KXED__FABRIC__SEEDS`（版本回退见 [`deploy/README.md`](../RECOVERY.md)）。先按下表选定与当前入口一致的 rollback overlay，并将其镜像同样固定为当前生产的 `@sha256:` digest：

| 当前入口类型 | 目标 `rollback_overlay` |
| --- | --- |
| 无公网入口（ClusterIP） | `deploy/k8s/rollback/app` |
| Gateway API | `deploy/k8s/rollback/gateway-api` |
| Traefik Ingress + L4 Service | `deploy/k8s/rollback/ingress` |

- **从 `app` 缩回 N=1**：因 `maxSurge: 0, maxUnavailable: 1` 会先停光旧 Pod 再拉起单节点新 Pod（防止新旧不同 quorum 并存产生双主），请在停服窗口或摘除外部流量后执行：

```bash
rollback_overlay=deploy/k8s/rollback/gateway-api
kubectl apply -k "$rollback_overlay"
kubectl -n kxed rollout status deployment/kxed --timeout=120s
```

- **从 `split` 两阶段无损缩回 N=1**：先拉起 `stage-app` 等新 Pod 就绪，再切流并清理旧拆分负载（`stage-app` 与最终 overlay 必须固定同一镜像 digest）：

```bash
rollback_overlay=deploy/k8s/rollback/gateway-api
kubectl apply -k deploy/k8s/rollback/stage-app
kubectl -n kxed rollout status deployment/kxed --timeout=120s
kubectl apply -k "$rollback_overlay"
for service in kxed-http kxed-tcp kxed-udp; do
  kubectl -n kxed get endpointslice \
    -l "kubernetes.io/service-name=$service" \
    -o jsonpath='{range .items[*].endpoints[*]}{.targetRef.name}{" ready="}{.conditions.ready}{" terminating="}{.conditions.terminating}{"\n"}{end}'
done
```

检查三个 Service，各自只能剩下同一个 `ready=true` 的 app Pod，且无 `public` 或正在终止的端点。若仍指向旧 Pod，停止清理，核对选择器和新 Pod 的就绪状态。确认切流后才能移除旧负载。

```bash
kubectl -n kxed delete \
  deployment/kxed-public deployment/kxed-background \
  poddisruptionbudget/kxed-public poddisruptionbudget/kxed-background \
  --ignore-not-found --cascade=foreground --wait=true
kubectl -n kxed get deployment kxed -o jsonpath='{.spec.replicas}{"\n"}'
```

确认副本数为 1，Pod 指标 `kxed_fabric_live_nodes 1`、`kxed_fabric_sessions 0`。缩容操作到此结束。

## 下线整套环境

以下命令会删除所有工作负载和命名空间。仅用于专属的 `kxed` 环境，先核对集群、备份及网关归属。不要直接运行 `kubectl delete -k`，它会同时删除 Namespace，打断停机和云负载均衡器回收。

先删除负载与 PDB，等待 Pod 全部退出。

```bash
# 1. 前台级联删除负载与 PDB，等待全部 Pod 退出
kubectl -n kxed delete deployment --all --cascade=foreground --wait=true
kubectl -n kxed delete poddisruptionbudget --all --ignore-not-found --wait=true
kubectl -n kxed wait --for=delete pod -l app.kubernetes.io/name=kxed-example-full-backend --timeout=120s
test -z "$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend -o name)"

```

再按入口删除路由。Ingress 只执行 `kubectl -n kxed delete ingress kxed-http`。使用 Gateway API 时执行下面的命令，删除 `kxed-envoy` 前确认无其他命名空间依赖它。

```bash
kubectl -n kxed delete httproute kxed-http
kubectl -n kxed delete tcproute kxed-tcp
kubectl -n kxed delete udproute kxed-udp
kubectl -n kxed delete gateway kxed
kubectl delete gatewayclass kxed-envoy
```

最后删除 Service，等云负载均衡器回收后再删除命名空间。

```bash
kubectl -n kxed delete service kxed-http kxed-tcp kxed-udp --wait=true
kubectl delete namespace kxed --wait=true
```

## 执行运维命令

挑选一个运行中且负载较低的 Pod（命令进程共享该容器的内存 `limits.memory`），经 `kubectl exec` 继承其环境变量与挂载凭据执行运维子命令：

```bash
pod_name="$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}')"
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend about
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend task dead list --json
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend stat --remote 127.0.0.1:9090 --cluster
```

不加 `-it` 时无交互终端，执行破坏性子命令须带 `--force`；`split` 拓扑下任选 `public` 或 `background` Pod 均可操作同一份共享 Task 存储，完整子命令见 [运维命令](../../docs/guide/04-commands.md#内建命令)。

## 验证

无集群静态契约与单容器冒烟校验：

```bash
tests/deploy/static.sh
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
```

集群上线后核对滚动状态、EndpointSlice、镜像 `@sha256:` 固定、内网 `9090` 探针指标及 `terminationGracePeriodSeconds`（输出应为 `30`，且公网请求 `/metrics`、`/healthz`、`/readyz` 必须返回 403 或 404）：

```bash
for deployment in $(kubectl -n kxed get deployment -o name); do
  kubectl -n kxed rollout status "$deployment" --timeout=120s
done
kubectl -n kxed get endpointslice -l kubernetes.io/service-name=kxed-http
kubectl -n kxed get deployment \
  -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.spec.template.spec.containers[0].image}{"\n"}{end}'
pod_name="$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}')"
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:9090/healthz
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:9090/readyz
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:9090/metrics | grep '^kxed_ready '
kubectl -n kxed get deployment \
  -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.spec.template.spec.terminationGracePeriodSeconds}{"\n"}{end}'
```
