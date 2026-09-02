# Kubernetes 部署

所有目录运行 `examples/full-backend` 生成的同一个 image。`app` 是普通 backend，每个 Pod 默认同时提供公网协议、Job 和 Cron；`split` 使用配置开关把公网连接与后台执行分到 `public`、`background` Pod。业务代码、二进制、API 和 facade 完全相同。

## 构建 image

Docker build context 必须是仓库根目录：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
```

本地 kind 集群可直接加载：

```bash
kind load docker-image kxed-full-backend:local
```

`kxed-full-backend:local` 只用于本地 kind。生产先把 image 推送到受控 registry，取得 registry 返回的 `sha256` digest，再用独立安装的 Kustomize CLI 把所选 overlay 固定到该 digest。release branch 必须保留生成的 `images` 字段，不能只在 live Deployment 上执行一次临时 `kubectl set image`。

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

把 `selected_overlay` 设为本次唯一要应用的目录。Deployment 使用 `IfNotPresent`；digest 已固定内容，节点缓存不会产生同 tag 漂移。没有 `@sha256:` 的渲染结果不得用于生产。

## 选择一个最终 overlay

不带公网入口，只创建 ClusterIP Service：

```bash
kubectl apply -k deploy/k8s/app
kubectl apply -k deploy/k8s/split
```

Gateway API 与 Ingress overlay 已包含 workload。一次部署只应用下面四个目录之一，不能再单独重复应用 `app` 或 `split`：

```bash
kubectl apply -k deploy/k8s/gateway-api/app
kubectl apply -k deploy/k8s/gateway-api/split
kubectl apply -k deploy/k8s/ingress/app
kubectl apply -k deploy/k8s/ingress/split
```

从第一天就以 N=1 运行时，直接选择后文与入口匹配的最终 rollback overlay。它不是另一套 runtime，只是把同一个默认 `app` Deployment 固定为一个 replica 和空 seeds；扩到 N>1 时 apply 普通 `app` 或 `split` overlay。

Pod 用 downward API 的 `status.podIP` 注入 `KXED__FABRIC__POD_IP`，框架据此生成 Fabric 和 gossip advertise 地址，并用 headless `kxed-mesh` 发现 seed。`publishNotReadyAddresses` 保持 `false`，readiness 只依赖本 Pod listener、gossip task 和 advertise 完成，不依赖成员汇合；同时启动的 Pod 会先各自 ready，再通过 DNS seed 汇合。Fabric TCP `7900` 和 gossip UDP `7901` 只由同 namespace、带 `app.kubernetes.io/name=kxed-full-backend` 标签的 Pod 访问，不经过 Gateway、Ingress 或公网 LoadBalancer。Fabric 没有应用层 mTLS 或 gossip HMAC，跨 namespace 或跨信任域部署必须先提供等价的受控私网边界。

公开 Gateway API 和 Ingress 只匹配 full-backend 的业务路径以及 `/healthz`、`/readyz`，不匹配 `/metrics`。每个 Pod 都声明 `prometheus.io/scrape=true`、端口 `8080` 和路径 `/metrics`；Prometheus 使用 Pod discovery 直接抓取这些 Pod。`split` 必须同时抓 `public` 和 `background` Pod，不能只抓公开的 `kxed-http` Service。规则和标签合同见 [`deploy/observability`](../observability/README.md)。

清单不保存证书或私钥，示例 HTTP listener 是明文 `80/tcp`，业务 TCP、UDP 也不自动增加传输加密。公网部署必须由平台 LoadBalancer、Gateway/Ingress controller 或业务协议终止所需的 TLS 和对端认证；证书 Secret 由集群的密钥与证书流程提供，不能提交到本目录。

## Gateway API：HTTP、WebSocket、TCP 和 UDP

`gateway-api` 使用一个 `Gateway` 的三种 listener 和相应的 `HTTPRoute`、`TCPRoute`、`UDPRoute`。HTTPRoute 同时承载普通 HTTP 与 WebSocket upgrade。这里固定 Gateway API `v1.6.1` 与 Envoy Gateway `v1.9.0` 的兼容组合；从 Gateway API v1.6 起三种 Route 都在 Standard Channel，并使用 `gateway.networking.k8s.io/v1`。Envoy Gateway 1.9 必须在 v1.6 CRD 安装完成后启动。

示例 GatewayClass 使用 Envoy Gateway 默认 controller name：`gateway.envoyproxy.io/gatewayclass-controller`。`GatewayClass/kxed-envoy` 是 cluster-scoped，其他资源在 `kxed` namespace。安装顺序是 CRD -> controller -> kxed overlay；固定使用组织批准的版本。例如普通 `app`：

```bash
kubectl apply -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.1/standard-install.yaml
helm install eg oci://docker.io/envoyproxy/gateway-helm \
  --version v1.9.0 \
  --namespace envoy-gateway-system \
  --create-namespace \
  --set crds.enabled=false
kubectl apply -k deploy/k8s/gateway-api/app
kubectl wait --for=condition=Accepted gatewayclass/kxed-envoy --timeout=120s
```

拆分执行面时把 apply 路径替换为 `deploy/k8s/gateway-api/split`。controller 接管后，以下条件都必须为 `True`：

```bash
kubectl -n kxed wait --for=condition=Programmed gateway/kxed --timeout=120s
kubectl -n kxed get httproute,tcproute,udproute -o wide
kubectl -n kxed get httproute kxed-http -o jsonpath='{.status.parents[*].conditions}'
kubectl -n kxed get tcproute kxed-tcp -o jsonpath='{.status.parents[*].conditions}'
kubectl -n kxed get udproute kxed-udp -o jsonpath='{.status.parents[*].conditions}'
```

每条 Route 都必须同时出现 `Accepted=True` 和 `ResolvedRefs=True`；只有 apply 成功而 condition 未通过不算部署成功。版本和安装顺序见 https://gateway-api.sigs.k8s.io/guides/getting-started/introduction/ 和 https://gateway.envoyproxy.io/latest/install/install-yaml/ 。

单节点 kind 没有 LoadBalancer address，Gateway 顶层 `Programmed` 会保持 `AddressNotAssigned`；listener 仍可 Programmed，Envoy 的 NodePort 也可执行完整数据面验证。仓库 CI 和本机复现使用：

```bash
KXED_RUNTIME_CONTEXT=kind-kxed-runtime \
  tests/deploy/gateway-api-runtime.sh
```

该脚本要求已经按上面的固定版本安装 controller、把 `kxed-full-backend:local` load 进名为 `kxed-runtime` 的单节点 kind 集群，并 apply 一个 Gateway API overlay。它还保持 WebSocket uid 在线，验证 HTTP dispatch 的 Job 能把 Event push 回该连接，验证 result dispatch、UDP Presence push 和 public metrics 拒绝，并从 Pod 内抓取 private metrics；`split` 会实际经过 `public -> background -> public`。云集群有 LoadBalancer 实现，因此交付门槛仍是 Gateway 顶层 `Programmed=True`。

官方路由语义：

- HTTPRoute：https://gateway-api.sigs.k8s.io/reference/api-types/httproute/
- TCPRoute：https://gateway-api.sigs.k8s.io/guides/user-guides/tcp/
- UDPRoute：https://gateway-api.sigs.k8s.io/guides/user-guides/udp/

## Ingress：HTTP 和 WebSocket，L4 用 Service

Kubernetes Ingress API 已冻结，只描述 HTTP/HTTPS，不表达任意 TCP/UDP。这里的 Ingress 用显式 path allowlist 把 HTTP 和 WebSocket 送到 `kxed-http`，而 `kxed-tcp` 和 `kxed-udp` 分别是 `type: LoadBalancer` Service。集群必须预先提供名为 `nginx` 的受维护 IngressClass；如果平台的类名不同，按平台设置 `spec.ingressClassName`。本目录只提供标准 Ingress 资源，不捆绑 controller。

Ingress 边界见 https://kubernetes.io/docs/concepts/services-networking/ingress/ 。云平台必须分别支持 TCP 和 UDP LoadBalancer Service；检查每个 Service 的 `status.loadBalancer.ingress`，不要假定两个协议共享一个公网地址。

仓库 CI 使用 ingress-nginx controller `v1.15.1` 的官方 kind manifest，并校验下载文件的 SHA-256 后安装。HTTP 和 WebSocket 经 controller 的 NodePort，业务 TCP、UDP 经两个 `LoadBalancer` Service 自动分配的 NodePort；app、split 和 staged N=1 rollback 都执行同一套全协议验证。手工复现时先创建单节点 kind、加载 `kxed-full-backend:local`，再按 [ingress-nginx kind 部署文档](https://kubernetes.github.io/ingress-nginx/deploy/#kind)安装相同固定版本：

```bash
kubectl --context kind-kxed-ingress-runtime apply -k deploy/k8s/ingress/app
KXED_RUNTIME_CONTEXT=kind-kxed-ingress-runtime \
  tests/deploy/ingress-runtime.sh
```

## Capability 配置和生命周期

| workload | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---|---|---|
| `app` | 默认 `true` | 默认 `true` | 默认 `true` |
| `public` | `true` | `false` | `false` |
| `background` | `false` | `true` | `true` |

`app` 不设置三个开关，因此同时验证普通 backend 的零配置默认值。`public` 和 `background` 只是部署 preset，不进入业务 API、Facade 或 Fabric identity。`background` 仍在 `8080` 保留 health、readiness 和 metrics，但 public Service 不选择这些 Pod。

`startupProbe` 和 `livenessProbe` 使用 `/healthz`，`readinessProbe` 使用 `/readyz`。滚动发布设置 `maxUnavailable: 0`；Pod进入terminating时endpoint会被移出Service，应用收到SIGTERM后停止接入、handoff future delayed Job并最多抽空未开始Job 5s，再关闭Fabric session。Pod有20s退出窗口，比内部最坏deadline多5s余量；PodDisruptionBudget要求每种workload至少保留一个副本。容器以固定非root UID/GID运行，root filesystem只读，关闭privilege escalation、删除全部Linux capabilities，并且不挂载ServiceAccount token。

滚动替换、20秒退出窗口耗尽或Pod故障都可能丢失内存immediate/delayed Job。要求持久接纳、重试或故障恢复的业务必须在部署前使用durable outbox和幂等键，不能把Deployment rollout当作Job durability。

## 回到 N=1

N=1 rollback 不切换 binary、业务 API 或 feature。选择与当前入口一致的 rollback overlay；三者都渲染一个默认 capability 的 `app` Deployment，固定 `replicas: 1`、把 `KXED__FABRIC__SEEDS` 设为空值并把 `KXED__FABRIC__PLACEMENT__QUORUM` 设为 `1`：

| 当前入口 | rollback overlay |
|---|---|
| 无公网入口 | `deploy/k8s/rollback/app` |
| Gateway API | `deploy/k8s/rollback/gateway-api` |
| Ingress 加 L4 Service | `deploy/k8s/rollback/ingress` |

```bash
rollback_overlay=deploy/k8s/rollback/gateway-api
```

把变量改为表中唯一一个匹配目录。把所选 rollback overlay 保持为声明式来源；重新 apply 普通 overlay 会恢复它的副本数和 mesh seed。生产环境先按本页 image 流程，把会使用的 rollback overlay 固定到当前 release digest。

当前是 `app` 时直接 apply 最终 overlay。RollingUpdate 会保留旧 ready Pod，直到唯一的新 `app` Pod ready：

```bash
kubectl apply -k "$rollback_overlay"
kubectl -n kxed rollout status deployment/kxed --timeout=120s
```

当前是 `split` 时必须分两阶段，避免 public Service selector 在新 Pod ready 前切换造成空 endpoint。先 apply `stage-app`，它只创建一个默认 capability 的 `app` Deployment、PDB 和私网基础资源，不修改现有 public Service 或 Route。新 Pod ready 后再 apply 最终 overlay，随后删除拆分 workload。生产环境必须把 stage overlay 和最终 overlay 固定到同一个 image digest：

```bash
kubectl apply -k deploy/k8s/rollback/stage-app
kubectl -n kxed rollout status deployment/kxed --timeout=120s
kubectl apply -k "$rollback_overlay"
for service in kxed-http kxed-tcp kxed-udp; do
  kubectl -n kxed get endpointslice \
    -l "kubernetes.io/service-name=$service" \
    -o jsonpath='{range .items[*].endpoints[*]}{.targetRef.name}{" ready="}{.conditions.ready}{" terminating="}{.conditions.terminating}{"\n"}{end}'
done
kubectl -n kxed delete \
  deployment/kxed-public deployment/kxed-background \
  poddisruptionbudget/kxed-public poddisruptionbudget/kxed-background \
  --ignore-not-found --cascade=foreground --wait=true
kubectl -n kxed get deployment kxed -o jsonpath='{.spec.replicas}{"\n"}'
```

三个 EndpointSlice 都必须只输出唯一的 ready `app` Pod，且不能包含 `public` Pod 或 `terminating=true`，达到该条件后才能执行删除。kind runtime 使用 `tests/deploy/wait-app-endpoints.sh` 自动实施同一门禁。最后确认输出副本数为 `1`、`KXED__FABRIC__SEEDS` 为空，并从 Pod metrics 确认 `kxed_fabric_live_nodes 1` 和 `kxed_fabric_sessions 0`。成员视图未收敛前不把 rollback 标记为完成。扩回 N>1 时 apply 原入口的 `app` 或 `split` overlay，并等成员和 session 数达到预期后放量。

删除前先从外部负载均衡器和 DNS 摘除流量并等待连接 drain。不能直接执行 `kubectl delete -k`，因为每个最终 overlay 都包含 `Namespace/kxed`，这样会让 namespace 与 Pod 同时进入删除。先以前台级联删除 workload 和 PDB，确认 Pod 已退出：

```bash
kubectl -n kxed delete deployment --all --cascade=foreground --wait=true
kubectl -n kxed delete poddisruptionbudget --all --ignore-not-found --wait=true
kubectl -n kxed wait \
  --for=delete pod \
  -l app.kubernetes.io/name=kxed-full-backend \
  --timeout=120s
test -z "$(kubectl -n kxed get pod \
  -l app.kubernetes.io/name=kxed-full-backend \
  -o name)"
```

然后删除当前入口。Gateway API 部署执行：

```bash
kubectl -n kxed delete httproute kxed-http
kubectl -n kxed delete tcproute kxed-tcp
kubectl -n kxed delete udproute kxed-udp
kubectl -n kxed delete gateway kxed
kubectl delete gatewayclass kxed-envoy
```

Ingress 部署执行：

```bash
kubectl -n kxed delete ingress kxed-http
```

最后删除三个公网 Service，并等待云控制器释放外部负载均衡器，再把 namespace 作为最后一个集群内对象删除：

```bash
kubectl -n kxed delete service kxed-http kxed-tcp kxed-udp --wait=true
kubectl delete namespace kxed --wait=true
```

`GatewayClass` 是 cluster-scoped，资产把 `kxed-envoy` 视为这套部署独占的资源，不得与其他 namespace 共用。

## 验证

不需要集群的静态验证：

```bash
tests/deploy/static.sh
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
```

有集群时再验证 rollout、endpoint 和 Route condition：

```bash
for deployment in $(kubectl -n kxed get deployment -o name); do
  kubectl -n kxed rollout status "$deployment" --timeout=120s
done
kubectl -n kxed get endpointslice -l kubernetes.io/service-name=kxed-http
kubectl -n kxed get events --sort-by=.lastTimestamp
```

验证实际运行的 image、私网 metrics 和退出窗口：

```bash
kubectl -n kxed get deployment \
  -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.spec.template.spec.containers[0].image}{"\n"}{end}'
pod_name="$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-full-backend --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}')"
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:8080/healthz
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:8080/readyz
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:8080/metrics | grep '^kxed_ready '
kubectl -n kxed get deployment \
  -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.spec.template.spec.terminationGracePeriodSeconds}{"\n"}{end}'
```

生产的第一条命令必须只输出带 `@sha256:` 的 image，最后一条必须全部输出 `20`。Gateway 或 Ingress 的公网地址请求 `/metrics` 必须返回 403 或 404；Pod 内请求必须返回完整指标。
