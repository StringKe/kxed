# Kubernetes 部署

本目录使用同一份 `examples/full-backend` 镜像提供全功能多副本（`app`）、执行面拆分（`split`）及单节点（`rollback`）Kustomize 清单；自有应用可直接引用 `template` 基座按 [改造清单](../README.md#改造清单) 定制。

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

`App::cron` 代次默认取二进制构建时刻（固定 `SOURCE_DATE_EPOCH` 前提见 [回退到上一版 binary](../README.md#回退到上一版-binary)），正常更新 digest 无需额外配置；`kubectl rollout undo` 回退上一版 digest 且需恢复上一版 Cron 声明时，临时注入 `KXED__TASKS__CRON__GENERATION`（取当前 `date +%s`），下次发版前移除（见 [TASK 第 5 节](../../crates/runtime/docs/TASK.md#5-trigger-和-cron-occurrence)）。

## 选择一个最终 overlay

应用 overlay 前，必须按顺序在 `kxed` 命名空间创建三项必选 Secret（本地 `kind` 测试可用 `cargo xtask kustomize-prepare <context>` 在 `kind-kxed-runtime`、`kind-kxed-ingress-runtime` 或 `kind-kxed-rolling` 一键建好测试库与随机凭据，严禁用于生产）：

```bash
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
kubectl -n kxed create secret generic kxed-fabric \
  --from-literal=psk="$(openssl rand -hex 32)"
```

Secret 与配置挂载硬性约束（由 `cargo xtask kustomize-contract` 静态拦截）：

- **挂载路径边界**：`kxed-resources` 独占挂载 `/etc/kxed/environments/production`；禁止设 `KXED_CONFIG_DIR`、禁止挂载 `/etc/kxed` 根或非 production 子路径、禁止用 `envFrom` 引入 ConfigMap。
- **密钥引用方式**：禁止用 ConfigMap 存放密钥，容器 `env` 引用 `KXED_CREDENTIALS_KEY`、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY`、`KXED__SESSION__COOKIE__PROTECTION__KEY`、`KXED__FABRIC__PSK`、`KXED__FABRIC__PSK_ACCEPT` 时只能用 `secretKeyRef`。
- **外部存储与主密钥**：`database.toml` 必须显式写出连接池参数（覆盖基础层单连接 SQLite 默认值）；`app.toml` 全集群共用（轮换见 [crypto 轮换](../../crates/core/src/crypto/README.md#轮换)），`auth.toml` 提供受保护路由所需的 HS256 JWT 密钥（见 [full-backend 安全边界](../../examples/full-backend/README.md#安全边界)），Deployment 强制 `KXED__SESSION__COOKIE__SECURE=true` 要求前置入口终止 TLS。
- **Fabric 发现与 PSK 轮换**：Pod 经 downward API 注入 `KXED__FABRIC__POD_IP`，并通过 `publishNotReadyAddresses: true` 的 headless `kxed-mesh` 在就绪前完成 gossip 汇合；轮换 PSK 按 [Fabric 密钥轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换) 三阶段改 `psk`/`psk_accept` 并 `rollout restart`（见 [`SECURITY.md`](../../SECURITY.md)）。
- **可信代理与豁免网段**：直连 `app`/`split` 设 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer`；`ingress/*` 与 `gateway-api/*` 设为 `forwarded_headers`（前置 L4 LB 须保留源 IP），并将 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` 设为真实 Pod 网段（示例为 `10.244.0.0/16`，见 [来源地址与限流](../README.md#来源地址与限流)）。
- **入口命名空间标签**：部署前必须给网关 Pod 所在 namespace 打标签 `kubectl label namespace <ingress-namespace> kxed.io/http-ingress=true`（`hostNetwork` 控制器改为节点 `ipBlock`），否则 `8080` 流量被 NetworkPolicy 拦截超时。

按是否包含公网入口，只选择**唯一一个**最终 overlay 执行 apply（切勿叠加 apply 多个目录）：

```bash
# 仅集群内 ClusterIP（任选其一）
kubectl apply -k deploy/k8s/app
kubectl apply -k deploy/k8s/split

# 带公网入口（四选一；首日 N=1 直接选下文对应的 rollback overlay）
kubectl apply -k deploy/k8s/gateway-api/app
kubectl apply -k deploy/k8s/gateway-api/split
kubectl apply -k deploy/k8s/ingress/app
kubectl apply -k deploy/k8s/ingress/split
```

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
kubectl apply -k deploy/k8s/gateway-api/app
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

Ingress 仅承载 HTTP/HTTPS（显式路径白名单转至 `kxed-http`，见 [Kubernetes Ingress 文档](https://kubernetes.io/docs/concepts/services-networking/ingress/)），`kxed-tcp` 与 `kxed-udp` 由独立的 `type: LoadBalancer` Service 暴露（云厂商须支持独立 TCP/UDP LB，分别检查各自的 `status.loadBalancer.ingress`）。

本目录绑定 Traefik（`spec.ingressClassName: traefik`；`ingress-nginx` 已于 2026 年 3 月退役，见 [退役公告](https://kubernetes.io/blog/2025/11/11/ingress-nginx-retirement/)，Contour 缺少单 IP 并发限制，见 [Contour 注解文档](https://projectcontour.io/docs/main/config/annotations/)），替换其他控制器时必须等价实现下表三项能力：

| 网关能力 | Traefik 资源配置 | 作用与实测行为 |
| --- | --- | --- |
| 单客户端并发上限 256 | `Middleware/kxed-client-limit`（`inFlightReq: 256`，`sourceCriterion.ipStrategy: {}`） | 接管被豁免 Pod 网段后的单源限制，同源第 257 个 `/ws` 升级回 429，不影响其他路径 |
| 上游空闲连接上限 20 秒 | `ServersTransport/kxed-upstream`（`forwardingTimeouts.idleConnTimeout: 20s`） | 短于应用 30s 读头时限（Traefik 默认 90s），消除连接复用竞态导致的 502 |
| WS 保活与流式请求体直通 | 保持默认不设限 | 已升级 WS 无空闲超时（[traefik#8668](https://github.com/traefik/traefik/issues/8668)）配合服务端 15s Ping 持续保活；关闭缓冲与重试，由 `server.http.max_body_bytes` 统一限体积 |

本机 `kind` 验证固定使用 Traefik Helm chart `42.4.2`（Traefik `v3.7.19`），执行 `cargo xtask k8s-runtime ingress`（镜像源异常时加前缀 `KXED_SERVICES_REGISTRY=` 直连 Docker Hub）会自动按下列参数安装控制器并跑通全套准入、200s 静置保活与回滚测试（`api.insecure=true` 仅供测试脚本核对 CRD 挂载，生产严禁开启）：

```bash
helm install traefik traefik --repo https://traefik.github.io/charts --version 42.4.2 \
  --namespace traefik --create-namespace \
  --set service.spec.type=NodePort \
  --set providers.kubernetesIngress.publishedService.enabled=false \
  --set providers.kubernetesIngress.ingressEndpoint.ip=<kind 节点地址> \
  --set api.insecure=true
```

## Capability 配置和生命周期

| Workload | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
| --- | --- | --- | --- |
| `app` | 默认 `true` | 默认 `true` | 默认 `true` |
| `public` | `true` | `false` | `false` |
| `background` | `false` | `true` | `true` |

数据面后端与容器生命周期契约：

- **共享 Redis 与进程内数据面**：`app` 与 `split` 多副本同时接 HTTP，`KXED__FABRIC__ALLOW_PROCESS_LOCAL` 仅写 `cache`，并强制将 `session`、`cache`、`security.rate_limit` 后端设为 `redis`（Redis 须配 `maxmemory-policy noeviction`，见 [cache Redis 后端](../../crates/plugins/docs/CACHE.md#redis-后端) 与 [N>1 preset 的共同取值](../README.md#n1-preset-的共同取值)）；`public` 另设 `KXED__RESIDENTS__HOSTING__ENABLED=false`（见 [split 拓扑里的 Resident](../README.md#split-拓扑里的-resident)）。
- **探针与启动预算**：`startupProbe`（`periodSeconds: 2`、`timeoutSeconds: 2`、`failureThreshold: 30`，共 60s 预算）与 `livenessProbe` 请求 `9090` 的 `/healthz`；调大数据库、Redis 或 Task 的 `startup_timeout`（默认各 10s）时必须同步调大 `failureThreshold`。
- **就绪门控**：`readinessProbe` 请求 `9090` 的 `/readyz`；承载 Resident 的 Pod 首次就绪需等待 gossip 汇合加接管跨度（默认 7.5s，期间回 `503` `resident takeover pending`），运行期放置面连续 degraded 超 30s 也会回 `503` 摘流（见 [`RESIDENT.md`](../../crates/runtime/docs/RESIDENT.md)）。
- **无损停机与安全加固**：收到 SIGTERM 后 `/readyz` 立即转 `503`（`draining`），继续接纳请求满 `server.shutdown.drain_delay`（默认 5s）后再停止接纳并排空，严禁配置 `preStop`，固定 `terminationGracePeriodSeconds: 30`（见 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)）；容器全程非 root、只读根文件系统、禁提权、清空 Linux capabilities 且不挂 ServiceAccount token。

### 内存上限

示例清单中的 `limits.memory: 512Mi` 仅作起点（假设各队列未同时打满），超限触发 OOMKill 后在途 Task 会在租约到期后由其他副本接管。框架各项有界内存预算（详见 [`docs/LIMITS.md`](../../docs/LIMITS.md#1-有界资源)）如下：

| 预算 | 配置键 | 默认上限 | 出处 |
| --- | --- | --- | --- |
| Task ready 队列 | `tasks.ready.bytes` | 64MiB | [CONFIGURATION](../../docs/CONFIGURATION.md) Task 节 |
| Task 定时项 | `tasks.scheduled.bytes` | 128MiB | 同上 |
| Task 结果 | `tasks.results.bytes` | 128MiB | 同上 |
| MapReduce 子任务 payload 与结果 | `tasks.map.total_bytes` | 256MiB | 同上 |
| Resident mailbox | `residents.capacity.mailbox_bytes` | 64MiB | CONFIGURATION Resident 节 |
| Resident id | `residents.capacity.id_bytes` | 8MiB | 同上 |
| Livecell 跨节点转发暂存 | `livecell.forward.stream_budget_bytes` | 64MiB × 2 | CONFIGURATION Livecell 节 |
| HTTP 在途请求体 | `server.http.max_in_flight_body_bytes` | 64MiB，或 `max_body_bytes`、`grpc.max_message_bytes` 中更大者 | [SPEC](../../docs/SPEC.md) 5.1 节 |
| WS、TCP、UDP outbound | 固定，无配置键 | 64MiB | [SPEC](../../docs/SPEC.md) 连接 outbound 一节 |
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
- **`split`（2+2 副本，quorum 3）**：`public` 设 `maxUnavailable: 0, maxSurge: 1`，`background` 设 `maxUnavailable: 1, maxSurge: 0`（峰值 5 < 6，下限 3 >= 3）；两个 PDB 各保 1 副本，因此节点维护（node drain）必须与发布错开，且**每次只 drain 一个节点**等替换 Pod 就绪后再继续（全员 NotReady 时默认 `IfHealthyBudget` 会拦阻驱逐，先恢复外部依赖，切勿改 `AlwaysAllow`）。
- **峰值节点告警复位**：优雅退出的 Pod 会发 Departing 自动回落高水位；若发生 OOMKill 或 SIGKILL 残留 `KxedPlacementQuorumUndersized`，滚动重启或调用 `Running::reset_fabric_peak_live_nodes()` 复位（见 [`deploy/observability`](../observability/README.md)）。本机与集群滚动零损压测命令为 `cargo xtask shutdown-load` 与 `cargo xtask k8s-rolling`（判据见 [可靠性场景](../../docs/RELIABILITY.md#停机滚动发布与新旧版本混跑)）。

跨越 Fabric Hello version 或 Task `ENVELOPE_FORMAT` 等不兼容变更时（见 [不能滚动的升级](../README.md#不能滚动的升级) 与 [回退表](../README.md#回退到上一版-binary)，混跑验证用 `cargo xtask upgrade-mix`），必须在停服窗口内先缩至 0 再整批拉起新版本：

```bash
kubectl -n kxed scale deployment -l app.kubernetes.io/name=kxed-example-full-backend --replicas=0
kubectl -n kxed wait --for=delete pod -l app.kubernetes.io/name=kxed-example-full-backend --timeout=60s
kubectl apply -k "$selected_overlay"
```

持久 Task、定时项、Cron 与 MapReduce 状态均落库保存，Pod 重建或超时后由其他实例按租约至少一次接管；业务副作用须幂等，跨业务库与 Task 的原子提交使用 outbox。

### 多实例长任务滚动发布

若 `background` 节点运行超过 `terminationGracePeriodSeconds`（30s）的长任务，推荐配合 `split` 拓扑与内网 `9090` 管理端口的 `/drain/tasks` 做两阶段滚动交还（业务代码写法见 [后台任务教程](../../docs/guide/10-tasks.md#断点续跑与滚动交还)）：

- **先起新副本再排空旧副本**：使用 `split` 拓扑隔离 `public` 与 `background`；若不启用 Resident 或在满足 `2 × quorum > sum(replicas + maxSurge)` 的副本预算下，为执行任务的 Deployment 设置 `maxSurge: 1`、`maxUnavailable: 0`，确保新 Pod 先进入就绪态准备接手任务。
- **两阶段预排空与秒级交还**：下线旧 Pod 前，先向其内网管理端口 `9090` 发送 `POST /drain/tasks`（绝不通过 Service/Route 暴露到公网），停止领取新任务并激活 `ctx.drain_token()`；长任务检测到 `ctx.is_draining()` 后调用 `ctx.yield_for_handoff(&state).await`，保存检查点并零延迟释放租约退回 `Queued`，由新 Pod 秒级读回检查点续跑（不消耗业务重试次数）。随后轮询 `GET /drain/tasks` 直到 `in_flight` 归零再让 Kubernetes 发送 SIGTERM 终止 Pod：

```bash
# 阶段 1：经内网 9090 端口触发旧 Pod 任务预排空
kubectl -n kxed exec "$old_pod" -- curl --fail --silent -X POST http://127.0.0.1:9090/drain/tasks
# 阶段 2：轮询确认在途长任务已交还归零（{"draining":true,"in_flight":0}）
kubectl -n kxed exec "$old_pod" -- curl --fail --silent http://127.0.0.1:9090/drain/tasks
```

## 副本分散与成员身份

为防止单节点宕机同时损失多个副本跌破 quorum，所有多副本 Deployment 均配置两条带 `matchLabelKeys: [pod-template-hash]` 的 `topologySpreadConstraints`：按 `kubernetes.io/hostname` 设 `maxSkew: 1` 与 `DoNotSchedule` 强制跨节点打散，按 `topology.kubernetes.io/zone` 设 `ScheduleAnyway` 尽量跨可用区分布。

各 Deployment 仅声明 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`（`app` 为 `3`，`split` 为 `4`，`rollback` 为 `1`），禁止手写 `KXED__FABRIC__PLACEMENT__QUORUM`；同时不写静态 `fabric.node_id` 与 `fabric.generation`，Pod 每次重建生成新身份，`kxed_placement_unstable_identity` 指标为 `1` 属正常现象。

## 回到 N=1

```mermaid
flowchart LR
    term["旧 Pod 收到 SIGTERM"] --> ready503["/readyz 立即回 503 (draining) 触发 EndpointSlice 摘流"]
    ready503 --> grace["等待 drain_delay (5s) 后在 30s 窗口内排空连接与插件"]
    s1["阶段 1: apply rollback/stage-app 拉起单副本 app Pod"] --> s2["等待新 app Pod ready (不影响现有 split 流量)"]
    s2 --> s3["阶段 2: apply 最终 rollback overlay 切换 Service selector"]
    s3 --> s4["核对 EndpointSlice 仅含新 app Pod 后删除 public 与 background"]
```

缩回 N=1 仅将负载收敛为单副本 `app` 并清空 `KXED__FABRIC__SEEDS`（版本回退见 [`deploy/README.md`](../README.md#数据层运维)）。先按下表选定与当前入口一致的 rollback overlay，并将其镜像同样固定为当前生产的 `@sha256:` digest：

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
# 确认三个 Service 的 EndpointSlice 仅剩唯一 ready=true 的 app Pod 且无 public/terminating 后执行删除
kubectl -n kxed delete \
  deployment/kxed-public deployment/kxed-background \
  poddisruptionbudget/kxed-public poddisruptionbudget/kxed-background \
  --ignore-not-found --cascade=foreground --wait=true
kubectl -n kxed get deployment kxed -o jsonpath='{.spec.replicas}{"\n"}'
```

回退完成后核对副本数为 `1`、Pod 指标 `kxed_fabric_live_nodes 1` 且 `kxed_fabric_sessions 0`。需彻底下线整套环境时，严禁直接 `kubectl delete -k`（会同时删除 `Namespace/kxed` 打断优雅停机与云 LB 回收），必须按「负载与 PDB -> 网关路由 -> 公网 Service -> Namespace」顺序逐级清理：

```bash
# 1. 前台级联删除负载与 PDB，等待全部 Pod 退出
kubectl -n kxed delete deployment --all --cascade=foreground --wait=true
kubectl -n kxed delete poddisruptionbudget --all --ignore-not-found --wait=true
kubectl -n kxed wait --for=delete pod -l app.kubernetes.io/name=kxed-example-full-backend --timeout=120s
test -z "$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend -o name)"

# 2. 按入口类型清理路由（Gateway API 执行前 5 条，Ingress 执行最后 1 条；kxed-envoy 不可跨命名空间混用）
kubectl -n kxed delete httproute kxed-http
kubectl -n kxed delete tcproute kxed-tcp
kubectl -n kxed delete udproute kxed-udp
kubectl -n kxed delete gateway kxed
kubectl delete gatewayclass kxed-envoy
# 或 Ingress 部署：kubectl -n kxed delete ingress kxed-http

# 3. 删除 Service 等待云端回收外部 LB，最后删除 namespace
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
