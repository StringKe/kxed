# Kubernetes 部署

所有目录运行 `examples/full-backend` 生成的同一个 image。`app` 是普通 backend，每个 Pod 默认同时提供公网协议、Task 和 Cron；`split` 使用配置开关把公网连接与后台执行分到 `public`、`background` Pod。业务代码、二进制、API 和 facade 完全相同。

`template` 是只带 HTTP、运维端口、Task 存储与 Fabric、不带任何 plugin 取值的通用单应用基座；`full-backend` component 在它上面追加 full-backend 的具名 TCP、UDP 监听、它们的入站规则、session cookie 设置、`security.trusted_proxy.policy` 与三项 redis backend，`app` 就是 `template` 加这个 component 再加业务 TCP、UDP Service，`split` 与 `rollback/stage-app` 同样引入它。

自有应用引用 `template`，按 [改造清单](../README.md#改造清单) 逐行改：除 image 与名字外，`template` 是 3 副本带 seeds，注册了 `SecurityPlugin` 或 `SessionPlugin` 的应用要么配好共享 Redis，要么扩充 `KXED__FABRIC__ALLOW_PROCESS_LOCAL`，否则 Pod 启动失败；注册了 `SecurityPlugin` 的应用还要在自己的 component 里写 `security.trusted_proxy.policy`，直连写 `peer`，接入自有 Ingress 或 Gateway 时写 `forwarded_headers`，`template` 与 image 都不给缺省值，漏写时 Pod 同样启动失败。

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

`App::cron` 计划的代次缺省取 image 内 binary 的构建时刻（构建设了固定 `SOURCE_DATE_EPOCH` 时的前提见 [回退到上一版 binary](../README.md#回退到上一版-binary)），换 digest 不用改 Deployment：滚动更新中被重启的旧 ReplicaSet Pod 代次更低，不会取消或改写新版本声明的计划。`kubectl rollout undo` 回到旧 digest 时新版本加的计划继续保留；要让旧版本的 `App::cron` 声明重新生效，给 Deployment 加环境变量 `KXED__TASKS__CRON__GENERATION`，值取 undo 时的 `date +%s`，再次滚动到新 digest 前先移除它，规则见 [SPEC 第 7.5 节](../../docs/SPEC.md#75-trigger-和-cron-occurrence)。

## 选择一个最终 overlay

全部应用 workload 必须使用同一个 Task 存储 Secret，包含由部署方选择的共享 PostgreSQL URL。full-backend 的 Task 存储 namespace 与 `fabric.cluster.id` 都是 `kxed-production`，自有应用按 [改造清单](../README.md#改造清单) 换成自己的名字，和其他应用共用一个 Task 库时 namespace 必须不同；缩回 N=1 仍保留这份配置。先从 secret manager 把实际 URL 写入受保护文件，再创建 Secret：

```bash
: "${TASK_URL_FILE:?set the protected file containing the shared Task database URL}"
kubectl create namespace kxed --dry-run=client -o yaml | kubectl apply -f -
kubectl -n kxed create secret generic kxed-task-storage \
  --from-file=url="$TASK_URL_FILE"
```

Secret 引用不是 optional，缺失时 Pod 不能启动；配置错误时 image 的 `ENTRYPOINT` 先跑的预检打印 `config check: FAIL` 报告后退出，不绑定端口；数据库无法连接或初始化时应用启动失败。不要把每个 Pod 的临时目录或独立 SQLite 文件作为共享数据源。full-backend 已启用 PostgreSQL、MySQL、Redis 与 Valkey Task 驱动，自行组合 facade 的应用按数据源启用 `task-postgres`、`task-mysql` 或 `task-redis` feature；框架不按 Pod 数量选择驱动或数据源。

应用还把 `kxed-resources` Secret 挂到 `/etc/kxed/environments/production`。`KXED_ENV=production` 下它是 image 内 `/etc/kxed` 基础层的 overlay，文件只覆盖写出的 key，其余取值与 compose `n1` 相同。

- Deployment 不设置 `KXED_CONFIG_DIR`，不用 `envFrom` 从 ConfigMap 或 Secret 批量引入环境变量（其中的键绕过环境变量合同），也不把卷挂到 `/etc/kxed`、`/etc/kxed/environments` 或用 subPath 挂到 production overlay 之外的 `/etc/kxed/<name>.toml`，否则基础层被整体或逐文件替换。`cargo xtask kustomize-contract` 拒绝这些写法，并要求该挂载点只来自 `kxed-resources` Secret。
- 密钥环境变量 `KXED_CREDENTIALS_KEY`、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY`、`KXED__SESSION__COOKIE__PROTECTION__KEY`、`KXED__FABRIC__PSK` 与 `KXED__FABRIC__PSK_ACCEPT` 出现在任一容器（含 init 容器）的 `env` 里时只能写 `valueFrom.secretKeyRef`，字面 `value` 会把密钥提交进仓库；ConfigMap 的 `data` 与 `binaryData` 也不能带这些键；任一容器的 `envFrom` 只能整体引用 Secret（`secretRef`），带 `prefix` 的 ConfigMap 能把短键拼成密钥名。`cargo xtask kustomize-contract` 拒绝这两种写法，报错不带取值。
- kind runtime smoke 在 Pod 内请求 `/plugins`，断言 Set-Cookie 名是基础层的 `kxed_full_backend`。
- 基础层的 `database.toml` 按单连接 SQLite 设置连接池，Secret 里的 `database.toml` 必须同时写出连接池字段，external 示例已经包含。
- Secret 的 `app.toml`（`key = ".."`，即 `app.key`）提供全集群一致的应用主密钥，Session cookie 密钥由它派生，不另外配置；`session.toml` 只写 cookie 名、`secure` 与保护模式等非密钥项，显式写 `session.cookie.protection.key` 时 session 只用它。`database.toml` 与 `redis.toml` 分别提供业务数据库和共享 Redis；`full-backend` component 与 `split` 的两个 Deployment 在 env 里把 session、cache 与限流的 backend 显式写成 `redis`，三者都用 `redis.toml` 的 `url` 指向的 Redis。`auth.toml` 的 `[jwt] secret`（即 `auth.jwt.secret`）提供全集群一致的 HS256 JWT 签名密钥。
- Ingress 与 Route 照常发布 `/ws`、`/push`、`/broadcast`、`/jobs`、`/compute` 等路径，应用对它们要求 JWT，匿名请求得到 401，访问规则见 [full-backend 安全边界](../../examples/full-backend/README.md#安全边界)；缺少签名密钥时 Pod 拒绝启动。

`database.toml`、`redis.toml` 与 `session.toml` 的结构见 [external 示例](../../examples/full-backend/config/environments/external)；实际 URL、`app.key` 和 JWT 签名密钥由部署方提供，示例目录不带密钥。`app.key` 是标准 base64，解码后至少 64 字节，生成一次后全部 Pod 共用，已有的 `app.toml` 不覆盖，换 key 按 [crypto 轮换](../../crates/core/src/crypto/README.md#轮换) 进行：

```bash
: "${RESOURCE_CONFIG_DIR:?set the protected directory containing external resource TOML files}"
[ -e "$RESOURCE_CONFIG_DIR/app.toml" ] \
  || printf 'key = "%s"\n' "$(openssl rand 64 | base64 | tr -d '\n')" > "$RESOURCE_CONFIG_DIR/app.toml"
kubectl -n kxed create secret generic kxed-resources \
  --from-file=app.toml="$RESOURCE_CONFIG_DIR/app.toml" \
  --from-file=database.toml="$RESOURCE_CONFIG_DIR/database.toml" \
  --from-file=redis.toml="$RESOURCE_CONFIG_DIR/redis.toml" \
  --from-file=session.toml="$RESOURCE_CONFIG_DIR/session.toml" \
  --from-file=auth.toml="$RESOURCE_CONFIG_DIR/auth.toml"
```

仓库的本地运行验证可用 `cargo xtask kustomize-prepare <context>` 准备 PostgreSQL、Redis 和随机 Secret。该命令只接受仓库的三个 kind 测试 context（`kind-kxed-runtime`、`kind-kxed-ingress-runtime` 与 `cargo xtask k8s-rolling` 独占的 `kind-kxed-rolling`），与 `tests/deploy` 运行脚本的 context 要求一致，要求 `kxed` namespace 尚不存在，并拒绝覆盖已有资源。PostgreSQL 使用 PVC，应用 Pod 重建后 Task 数据保留；删除测试 namespace 会清理该 fixture。该命令不用于生产配置。

`app` 与 `split` 的 workload 写 `KXED__SECURITY__TRUSTED_PROXY__POLICY=peer`（`app` 的这一项由 `full-backend` component 追加；`template` 不写，自有应用在自己的 component 里写），限流按连接对端计 key。`ingress/*`、`gateway-api/*` 与对应的 `rollback` overlay 引入 `forwarded-headers` component，把 `app` 与 `public` workload 改成 `forwarded_headers`：公网 HTTP 只经 controller 进入，按连接对端计 key 会把全部客户端算成 controller Pod 的少数地址，而 controller 追加在 `X-Forwarded-For` 最右侧的是它看到的客户端地址。

controller 前面还有一层 L4 负载均衡时，要让它保留客户端地址（`externalTrafficPolicy: Local` 或 PROXY protocol），否则最右一项是负载均衡节点。`background` 不对外服务 HTTP，保持 `peer`。

同一个 component 把 `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` 写成 kind 的 Pod 网段 `10.244.0.0/16`：业务 TCP 的连接准入按连接对端计来源，WebSocket、SSE 与流式 gRPC 在 `trusted_proxy.policy` 不是 `forwarded_headers` 时也是，经 controller 进入的连接对端都是 controller Pod。部署到其他集群时在自己的 overlay 里改成集群的 Pod 网段，controller 用 `hostNetwork` 时改成节点网段。豁免后单客户端的连接上限由 Ingress 的 `nginx.ingress.kubernetes.io/limit-connections: "256"` 承担；Envoy Gateway 的 `ClientTrafficPolicy.connection.connectionLimit` 只限 listener 的连接总数，没有按客户端的上限，见 [来源地址与限流](../README.md#来源地址与限流)。

最右一项只有在请求确实经过 controller 时才可信：能直连 Pod `8080` 的来源可以自己写这一项，伪造任意客户端地址，绕过限流与 Fly 登录失败计数。因此 `forwarded-headers` component 同时收窄 `kxed-ingress` NetworkPolicy，`8080` 只接受带 `kxed.io/http-ingress=true` 标签的 namespace。部署前给转发 HTTP 的 Pod 所在 namespace 打标签，ingress-nginx 是 controller 所在 namespace，Envoy Gateway 是 Envoy proxy Pod 所在的 namespace（默认 `envoy-gateway-system`，不是 Gateway 资源所在的 `kxed`）：`kubectl label namespace <ingress-namespace> kxed.io/http-ingress=true`。不打标签时经 controller 的 HTTP 请求全部超时。

controller 用 `hostNetwork` 运行时，流量来源是节点地址，namespaceSelector 选不中，要在自己的 overlay 里把这条规则的 `from` 改成节点网段的 `ipBlock`。`9443/9444` 的业务 TCP、UDP 经 LoadBalancer Service 直达 Pod，`full-backend` component 追加的那条规则对任意来源放行。`app` 与 `split` 不引入该 component，限流按连接对端计 key，`8080` 不收窄。

不带公网入口，只创建 ClusterIP Service：

```bash
kubectl apply -k deploy/k8s/app
kubectl apply -k deploy/k8s/split
```

每个 Deployment 都用 `secretKeyRef` 读取 Fabric 预共享密钥，因此 apply 之前必须先创建 Secret，否则 Pod 停在 `CreateContainerConfigError`：

```bash
kubectl create namespace kxed --dry-run=client -o yaml | kubectl apply -f -
kubectl -n kxed create secret generic kxed-fabric \
  --from-literal=psk="$(openssl rand -hex 32)"
```

Deployment 还以 `optional: true` 引用同一 Secret 的 `psk_accept` 键，注入 `KXED__FABRIC__PSK_ACCEPT`；平时 Secret 不写这个键。轮换 PSK 时按 [Fabric 密钥轮换](../../docs/FABRIC-TRANSPORT.md#密钥轮换) 的三阶段改 Secret 的 `psk` 与 `psk_accept`，每阶段执行一次 `kubectl -n kxed rollout restart deployment` 并等它完成，不必整批重建。环境变量只在容器启动时读取，单改 Secret 不生效。

`secretKeyRef` 故意不加 `optional: true`：Secret 名字写错时 Pod 起不来，而不是静默退回没有认证的 mesh。`rollback` 继承 `app` 的这条引用，seeds 为空的单节点不组成 mesh，但 Secret 仍须存在，扩回 N>1 时不必再补。密钥的安全属性、边界与轮换流程见 [`SECURITY.md`](../../SECURITY.md)。

image 内的 `/etc/kxed/environments/production/session.toml` 把 session cookie 设为 `Secure`，而 `kxed-resources` Secret 整卷挂在同一目录上，会把这份文件连同目录一起遮住。因此 full-backend 的每个 Deployment 另设 `KXED__SESSION__COOKIE__SECURE=true`（`app` 由 `full-backend` component 追加，`split` 的两个 Deployment 自带），环境变量优先于 Secret 里的文件，`kustomize-contract` 要求它们都写出 `"true"`；`template` 不带这一项，注册了 `SessionPlugin` 的自有应用在自己的 component 里追加。Secret 里的 `session.toml` 不能写 `secure = false`：环境变量会盖住它，写了也只会让配置读起来和实际行为不一致。浏览器只在 HTTPS 上回传 `Secure` cookie，入口必须终止 TLS。

Gateway API 与 Ingress overlay 已包含 workload。一次部署只应用下面四个目录之一，不能再单独重复应用 `app` 或 `split`：

```bash
kubectl apply -k deploy/k8s/gateway-api/app
kubectl apply -k deploy/k8s/gateway-api/split
kubectl apply -k deploy/k8s/ingress/app
kubectl apply -k deploy/k8s/ingress/split
```

从第一天就以 N=1 运行时，直接选择后文与入口匹配的最终 rollback overlay。它不是另一套 runtime，只是把同一个默认 `app` Deployment 固定为一个 replica 和空 seeds；扩到 N>1 时 apply 普通 `app` 或 `split` overlay。

Pod 用 downward API 的 `status.podIP` 注入 `KXED__FABRIC__POD_IP`，框架据此生成 Fabric 和 gossip advertise 地址，并用 headless `kxed-mesh` 发现 seed。`kxed-mesh` 设 `publishNotReadyAddresses: true`，DNS seed 同时返回未 ready 的 Pod。承载 Resident 放置的 Pod 在放置面第一次收敛前 `/readyz` 返回 503；如果 seed 只返回 ready Pod，空 namespace 首次部署或全部 Pod 同时重建时，各 Pod 都等对方 ready，gossip 永远无法汇合。发布未 ready 地址后，同时启动的 Pod 先经 DNS seed 汇合，放置面达到 quorum 后再各自 ready。该 Service 只承载 Fabric 与 gossip，不接业务流量，未 ready 的地址不会收到用户请求。Fabric TCP `7900` 和 gossip UDP `7901` 只由同 namespace、带同一个 `app.kubernetes.io/name` 标签（基座写 `kxed-app`，示例 overlay 换成 `kxed-example-full-backend`）的 Pod 访问，不经过 Gateway、Ingress 或公网 LoadBalancer。

Fabric TCP 用 `fabric.psk` 做 Noise 握手并加密全部帧，gossip datagram 同样经 PSK 派生的密钥加密；各 overlay 必须从 Secret 注入同一个 PSK，Pod 的 Fabric 端点不是 loopback，缺 PSK 时进程启动即失败。持有 PSK 的任一进程都能加入 mesh，端口暴露面仍要限制在受控私网，跨 namespace 或跨信任域部署必须先提供等价的边界。

公开 Gateway API 和 Ingress 只匹配 full-backend 的业务路径，任何 overlay 都不匹配 `/metrics`、`/healthz` 与 `/readyz`：每个 Pod 只在 `9090` 提供这三个 endpoint，业务端口 `8080` 对它们返回 404，`kustomize-contract` 拒绝发布它们的路由。每个 Pod 都声明 `prometheus.io/scrape=true` 和路径 `/metrics`；Prometheus 使用 Pod discovery 直接抓取这些 Pod。`split` 必须同时抓 `public` 和 `background` Pod，不能只抓公开的 `kxed-http` Service。规则和标签合同见 [`deploy/observability`](../observability/README.md)。

全部 overlay 都设 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`，三个探针与 `prometheus.io/port` 都指向名为 `management` 的容器端口 `9090`。`app` 与 `public` workload 的 `/healthz`、`/readyz`、`/metrics` 从业务端口移除，只留在 `9090`；`background` workload 关闭了公开连接，它的 `8080` 本身就是运维面，只绑 `127.0.0.1` 且不声明容器端口，Pod 外只能经 `9090` 访问这三个 endpoint。NetworkPolicy 只对带 `kxed.io/metrics-scraper=true` 标签的 namespace 放行 `9090`，部署前给 Prometheus 所在 namespace 打标签：`kubectl label namespace <monitoring> kxed.io/metrics-scraper=true`；kubelet 探针来自 Pod 所在 node，不受该规则限制。没有任何 Service、Ingress 或 Route 指向该端口。运维端口上的请求同样建立 request context、带 `x-request-id` 并计入 `kxed_connection_registry_entries`。探针因此不与业务共用 `8080` 的连接上限，业务连接占满时探针照常应答。

base 里有两条 NetworkPolicy。`kxed-ingress` 限制入站，规则见上文。`kxed-egress` 选中应用 Pod 后只放行下表三类出站，其余出站全部拒绝：

| 目的 | 端口 | 放行范围 | 缺少时的现象 |
|---|---|---|---|
| 集群 DNS | UDP 与 TCP `53` | `kube-system` namespace | seed 解析失败，mesh 不收敛 |
| Fabric | TCP `7900`、UDP `7901` | 同一 namespace 内带同一个 `app.kubernetes.io/name` 标签的 Pod | mesh 不收敛，放置面 degraded |
| Task 数据库、业务数据库与 Redis | TCP `5432`（PostgreSQL）、`3306`（MySQL）、`4000`（TiDB）、`6379`（Redis 与 Valkey） | 任意地址 | 启动期存储连接超时 |

数据存储的地址来自 `kxed-task-storage` 与 `kxed-resources` 里的 URL，base 不知道，所以第三条只按端口放行。部署方应在自己的 overlay 里给这条规则加上 `to`，收窄到实际的数据库与 Redis 地址；存储用了其他端口时改这条规则的端口。集群用 node-local DNS 这类不在 `kube-system` Pod 上的解析地址时，DNS 规则改成对应的 `ipBlock`。应用还要访问外部检索引擎、对象存储或 OTLP collector 时，为每个目的地补一条带 `to` 与端口的规则。`cargo xtask kustomize-contract` 要求 `kxed-egress` 存在、每条规则写出端口、DNS 只到 `kube-system`、Fabric 只到同 namespace 的应用 Pod，其余规则只开上表的数据存储端口。

清单不保存证书或私钥，示例 HTTP listener 是明文 `80/tcp`，业务 TCP、UDP 也不自动增加传输加密。公网部署必须由平台 LoadBalancer、Gateway/Ingress controller 或业务协议终止所需的 TLS 和对端认证；证书 Secret 由集群的密钥与证书流程提供，不能提交到本目录。

## Gateway API：HTTP、WebSocket、TCP 和 UDP

`gateway-api` 使用一个 `Gateway` 的三种 listener 和相应的 `HTTPRoute`、`TCPRoute`、`UDPRoute`。HTTPRoute 同时承载普通 HTTP 与 WebSocket upgrade。这里固定 Gateway API `v1.6.1` 与 Envoy Gateway `v1.9.0` 的兼容组合；从 Gateway API v1.6 起三种 Route 都在 Standard Channel，并使用 `gateway.networking.k8s.io/v1`。Envoy Gateway 1.9 必须在 v1.6 CRD 安装完成后启动。

`ClientTrafficPolicy/kxed-client-keepalive` 给 Gateway 的下游连接开 TCP keepalive（空闲 30s、间隔 10s、3 次）。应用自己的 keepalive 只覆盖 Envoy 到 Pod 这一跳，不加这条策略时静默消失的业务 TCP 客户端要等 Envoy `tcp_proxy` 默认 1 小时的空闲上限才断开；这个空闲上限同样会切断超过 1 小时不收发数据的在线连接，需要更长空闲的业务协议自带心跳。

`BackendTrafficPolicy/kxed-backend-idle` 把 `HTTPRoute/kxed-http` 上游（Envoy 到 Pod）的 HTTP 空闲连接上限设为 20s（`timeout.http.connectionIdleTimeout`，Envoy 默认 1 小时）。应用关闭空闲 30s 仍未发出下一个请求头的 keep-alive 连接，上游空闲上限必须短于它，否则 Envoy 可能把请求写到应用正在关闭的连接上，得到 `503 UC`，POST 等非幂等请求不会重发；20s 与 EC2、Compose 的 NGINX `keepalive_timeout 20s` 和 Caddy `keepalive 20s` 一致。

示例 GatewayClass 使用 Envoy Gateway 默认 controller name：`gateway.envoyproxy.io/gatewayclass-controller`。`GatewayClass/kxed-envoy` 是 cluster-scoped，其他资源在 `kxed` namespace。安装顺序是 CRD -> controller -> kxed overlay；固定使用组织批准的版本。例如普通 `app`：

```bash
kubectl apply -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.1/standard-install.yaml
helm install eg oci://docker.io/envoyproxy/gateway-helm \
  --version v1.9.0 \
  --namespace envoy-gateway-system \
  --create-namespace \
  --set crds.enabled=false
kubectl label namespace envoy-gateway-system kxed.io/http-ingress=true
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

单节点 kind 没有 LoadBalancer address，Gateway 顶层 `Programmed` 会保持 `AddressNotAssigned`；listener 仍可 Programmed，Envoy 的 NodePort 也可执行完整数据面验证。本机验证使用：

```bash
KXED_TEST_DEPLOY_RUNTIME_CONTEXT=kind-kxed-runtime \
  tests/deploy/gateway-api-runtime.sh
```

该脚本要求已经按上面的固定版本安装 controller、把 `kxed-full-backend:local` load 进名为 `kxed-runtime` 的单节点 kind 集群，并 apply 一个 Gateway API overlay。它还保持 WebSocket uid 在线，验证 HTTP 提交的 Task 能把 Event push 回该连接，验证 result dispatch、UDP Presence push 和 public metrics 拒绝，并从 Pod 内抓取 private metrics；`split` 会实际经过 `public -> background -> public`。云集群有 LoadBalancer 实现，因此交付门槛仍是 Gateway 顶层 `Programmed=True`。

官方路由语义：

- HTTPRoute：https://gateway-api.sigs.k8s.io/reference/api-types/httproute/
- TCPRoute：https://gateway-api.sigs.k8s.io/guides/user-guides/tcp/
- UDPRoute：https://gateway-api.sigs.k8s.io/guides/user-guides/udp/

## Ingress：HTTP 和 WebSocket，L4 用 Service

Kubernetes Ingress API 已冻结，只描述 HTTP/HTTPS，不表达任意 TCP/UDP。这里的 Ingress 用显式 path allowlist 把 HTTP 和 WebSocket 送到 `kxed-http`，而 `kxed-tcp` 和 `kxed-udp` 分别是 `type: LoadBalancer` Service。集群必须预先提供名为 `nginx` 的受维护 IngressClass；如果平台的类名不同，按平台设置 `spec.ingressClassName`。本目录只提供标准 Ingress 资源，不捆绑 controller。Ingress 带下列 ingress-nginx annotation：

| annotation | 取值 | 原因 |
|---|---|---|
| `proxy-read-timeout`、`proxy-send-timeout` | 3600 秒，与 EC2 和 Compose 的 NGINX 一致 | 服务端只在连接空闲 15 秒时发 WebSocket Ping，controller 默认的 60 秒会断开空闲 WebSocket |
| `proxy-request-buffering` | `"off"`，请求体直接流向应用 | controller 默认先缓冲完整请求体，超过 `client-body-buffer-size`（默认 8k）的部分同步写入临时文件，`aio_write` 只覆盖上游响应的临时文件，慢盘时这次写会挡住同一 worker 上的全部连接 |
| `proxy-body-size` | `"2m"`，与 EC2 和 Compose 的 NGINX `client_max_body_size 2m` 一致 | controller 默认 1m，低于应用 `server.http.max_body_bytes`、`security.max_body_bytes` 与 Livecell `max_upload_bytes` 的 2MiB 默认值，1MiB 到 2MiB 的上传会先被 controller 以 413 拒绝，应用日志与 `kxed_security_reject_total` 都看不到；应用调大上限时同步调大这一项 |
| `limit-connections` | `"256"`，与应用 `server.connections.max_per_source` 的默认值一致 | `forwarded-headers` component 豁免了 Pod 网段，应用不再按来源限制经 controller 的长连接，单个客户端 IP 的并发连接上限改由 controller 承担 |
| `proxy-next-upstream-tries` | `"2"`，只换一次 Pod | controller 默认对连接级错误在 Pod 间最多试 3 次，Pod 连接数满后「接入即关」时，全体 Pod 过载下每个请求会多出两轮连接 |

换用其他 controller 时按它的注解设置同等超时、请求体上限与单客户端连接上限、关闭请求体缓冲并限制重投次数。Gateway API 示例的 ClientTrafficPolicy 与 BackendTrafficPolicy 没有设请求体上限；平台在 Gateway 上另设上限时，取值不低于应用的上限。

ingress-nginx 到 Pod 的上游 keep-alive 空闲上限默认 60 秒，长于应用 30 秒的读头时限，controller 可能把请求写到应用正在关闭的连接上而回 502。部署前在 controller 的 ConfigMap（官方 manifest 中为 `ingress-nginx/ingress-nginx-controller`）设置 `upstream-keepalive-timeout: "20"`；这是 controller 全局项，Ingress 注解改不了，本目录的 Ingress 资源因此无法携带它。换用其他 controller 时同样把上游空闲上限设到 30 秒以下。

Ingress 边界见 https://kubernetes.io/docs/concepts/services-networking/ingress/ 。云平台必须分别支持 TCP 和 UDP LoadBalancer Service；检查每个 Service 的 `status.loadBalancer.ingress`，不要假定两个协议共享一个公网地址。

本机验证使用 ingress-nginx controller `v1.15.1` 的官方 kind manifest，校验下载文件的 SHA-256 后安装。HTTP 和 WebSocket 经 controller 的 NodePort，业务 TCP、UDP 经两个 `LoadBalancer` Service 自动分配的 NodePort；app、split 和 staged N=1 rollback 都执行同一套全协议验证。先创建节点带 `ingress-ready=true` 标签的单节点 kind 集群 `kxed-ingress-runtime`、加载 `kxed-full-backend:local`，再按 [ingress-nginx kind 部署文档](https://kubernetes.github.io/ingress-nginx/deploy/#kind)安装相同固定版本：

```bash
curl --fail --silent --show-error --location --output ingress-nginx-v1.15.1.yaml \
  https://raw.githubusercontent.com/kubernetes/ingress-nginx/controller-v1.15.1/deploy/static/provider/kind/deploy.yaml
echo '2a3ae008c8786431115502644e77ab398fdebfb721a5d1195ed3089cde3299df  ingress-nginx-v1.15.1.yaml' | shasum -a 256 --check
kubectl --context kind-kxed-ingress-runtime apply -f ingress-nginx-v1.15.1.yaml
kubectl --context kind-kxed-ingress-runtime -n ingress-nginx rollout status deployment/ingress-nginx-controller --timeout=180s
kubectl --context kind-kxed-ingress-runtime label namespace ingress-nginx kxed.io/http-ingress=true
cargo run --locked --quiet -p xtask -- kustomize-prepare kind-kxed-ingress-runtime
kubectl --context kind-kxed-ingress-runtime apply -k deploy/k8s/ingress/app
KXED_TEST_DEPLOY_RUNTIME_CONTEXT=kind-kxed-ingress-runtime \
  tests/deploy/ingress-runtime.sh
```

## Capability 配置和生命周期

| workload | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---|---|---|
| `app` | 默认 `true` | 默认 `true` | 默认 `true` |
| `public` | `true` | `false` | `false` |
| `background` | `false` | `true` | `true` |

`app` 不设置三个开关，因此同时验证普通 backend 的零配置默认值。`public` 和 `background` 只是部署 preset，不进入业务 API、Facade 或 Fabric identity。`background` 仍提供 health、readiness 和 metrics，但 public Service 不选择这些 Pod。

`public-deployment.yaml` 已设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`，Resident 落在 `background` Pod，原因与改法见 [split 拓扑里的 Resident](../README.md#split-拓扑里的-resident)。

N>1 preset 显式写出的判死与接管旋钮，以及 `KXED__FABRIC__ALLOW_PROCESS_LOCAL` 的含义，见 [N>1 preset 的共同取值](../README.md#n1-preset-的共同取值)。

`app` 与 `split` 的 public workload 都是多副本同时对外服务 HTTP，进程内 session 在那里不成立，两份 manifest 因此只写 `KXED__FABRIC__ALLOW_PROCESS_LOCAL=cache`，`kxed-resources` 的 `redis.toml` 必须给出 `url`。`full-backend` component（`app` 与 `rollback/stage-app` 经它引入）与 `split` 的两个 Deployment 把 `KXED__SESSION__BACKEND`、`KXED__CACHE__BACKEND` 与 `KXED__SECURITY__RATE_LIMIT__BACKEND` 写成 `redis`，session、cache 与限流计数都在共享 Redis 里；`kustomize-contract` 要求 full-backend 的每个 Deployment 都写出这三项、`template` 一项都不写。`cache` 的承认只在换成进程内 cache 的自定义镜像上生效，代价是命中率。

`split` 的 background workload 挂同一个 `kxed-resources` Secret，session 与限流同样落在这个 Redis 里，因此也只写 `cache`；这个取值依赖 Secret 里的 `redis.toml`，搬到没有 Redis 的环境时删掉三项 backend，与 Compose `split`、EC2 `kxed-background.env` 一样写 `cache,session,rate_limit`。缓存、锁与 session 共用该 Redis 的 `maxmemory`，`maxmemory-policy` 设为 `noeviction`，键形式与淘汰策略的影响见 [cache README 的 Redis 后端](../../plugins/cache/README.md#redis-后端)。

`template` 同样是 3 副本、只写 `cache`，但它不带 full-backend 的 `redis.toml` 约定：自有应用注册了 `SecurityPlugin` 或 `SessionPlugin` 时，二选一的改法见 [改造清单](../README.md#改造清单) 的「进程内数据面」一行。

`startupProbe` 和 `livenessProbe` 使用运维端口的 `/healthz`，`readinessProbe` 使用运维端口的 `/readyz`。

- 进程在全部 Plugin start 完成后才开始应答 `/healthz`。`startupProbe` 以 `periodSeconds: 2`、`timeoutSeconds: 2`、`failureThreshold: 30` 给出 60 秒启动预算，与 EC2 liveness 的 60 秒启动宽限一致。
- 这个预算必须大于各启动步骤的 `startup_timeout` 之和（`database.startup_timeout`、`redis.startup_timeout`、`tasks.storage.startup_timeout` 默认各 10 秒，最大 300 秒）。调大其中任一项时同步调大 `failureThreshold`，否则慢启动的 Pod 会在启动步骤自己超时前被 kubelet 反复重启。`cargo xtask kustomize-contract` 要求 `timeoutSeconds` 显式写出且 `failureThreshold × periodSeconds` 不小于 60 秒。
- 发布 `resident_hosting` 的进程在放置面连续 degraded 超过 30 秒后 `/readyz` 返回 503，因此长期 quorum 不成立的 Pod 会被摘出 Service。
- 发布 `resident_hosting` 的进程在接管门控第一次放行前 `/readyz` 也返回 503，正文原因行是 `reason: resident takeover pending`；放行一次后锁存，租约恢复不再摘流，合同见 [`docs/RESIDENT.md`](../../docs/RESIDENT.md)。新 Pod 从启动到首次 ready 至少要 gossip 汇合加一个接管跨度（默认 7.5 秒）。readinessProbe 在首次成功前失败不计入重启，也不受 `failureThreshold` 限制，所以 `periodSeconds: 5`、`failureThreshold: 2` 不需要为此调大；`startupProbe` 只看 `/healthz`，不受这段等待影响。滚动发布每个 Pod 因此多约 7.5 秒，`maxUnavailable: 1` 的 `app` 三副本依次替换，`tests/deploy` 的 `rollout status --timeout=180s` 覆盖它。

Pod 进入 terminating 时，kubelet 执行 preStop 与 endpoint controller 摘除 endpoint 是并行发生的，kube-proxy、Ingress 与 Gateway 看到摘除还要再经过一段传播；SIGTERM 若立即到达，传播完成前路由过来的请求会撞上已关闭 admission 的进程。因此：

- 三个 workload 都用 `preStop` 执行 `/bin/sleep 5`（image 基于 `debian:bookworm-slim`，自带 `sleep`），5 秒后应用才收到 SIGTERM，进程退出窗口与内部期限的构成见 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)。
- 宽限期从 preStop 开始计时，所以 `terminationGracePeriodSeconds` 为 25：5 秒 preStop 加 20 秒进程退出窗口，后者覆盖内部最坏停机时间并留有余量（构成见 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)），`cargo xtask kustomize-contract` 强制这一等式。
- PodDisruptionBudget 的下限见下文滚动策略一节：`app` 保留 quorum 个副本，`split` 每种 workload 保留一个副本。

容器以固定非 root UID/GID 运行，root filesystem 只读，关闭 privilege escalation、删除全部 Linux capabilities，并且不挂载 ServiceAccount token。

### 内存上限

各 Deployment 的 `limits.memory: 512Mi` 是示例起点，低于下面公式在默认预算下算出的值：它假定各项预算不会同时打满。超过 limit 的 Pod 会被 OOMKill，它持有的 Task 在租约到期后由其他合格实例接管。

框架持有的内存都有上限，[`docs/LIMITS.md`](../../docs/LIMITS.md#1-有界资源) 中 Task graph、Task ready、进程 outbound、Event subscriber、Presence route 等上限各自独立成立。下表列出这些预算，值是框架持有字节的上限，不是常驻用量：

| 预算 | 配置键 | 默认上限 | 出处 |
|---|---|---|---|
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

`public` 不执行 Task，Task 各行可以不计；`background` 不持有公网连接，HTTP 在途请求体、outbound、Presence 与 topic 各行可以不计。没有启用 Livecell 的应用不计 Livecell 一行。

HTTP 在途请求体一行是 handler 已读入、请求尚未结束的请求体字节合计，超出时带请求体的新请求得到 503。没有这项预算时上界是 `server.http.max_in_flight × server.http.max_body_bytes`，默认 4096 × 2MiB = 8GiB。调大 `max_body_bytes` 接收上传时，未设置的预算随之等于单个请求的上限，只够一个满额请求同时读入；按「并发上传数 × `max_body_bytes`」设置 `max_in_flight_body_bytes`，并把它计入 `ΣB`。

一个角色的 memory limit 按下式推导：

```text
limits.memory >= 1.25 × (R_idle + ΣB + (N - 1) × 16MiB + tasks.concurrency × W_task)
requests.memory = 压测稳态 RSS
```

| 项 | 含义 | 取值 |
|---|---|---|
| `R_idle` | 空闲进程 RSS | BENCH 的空闲 RSS 预算 10MiB |
| `ΣB` | 上表中该角色用到的预算之和，不含 Fabric session 一行 | 按角色启用的 capability 相加 |
| `(N - 1) × 16MiB` | 每个远端 session 的 inbound 与 outbound 各 8MiB | `N` 取滚动峰值，即 `replicas + maxSurge` 之和 |
| `tasks.concurrency × W_task` | 同时执行的 Task handler 自身的工作集，框架不计量 | `W_task` 是单个 handler 的峰值内存，由应用压测得到 |
| `1.25` | 分配器保留与碎片余量 | Linux glibc 下同时设 `MALLOC_ARENA_MAX=2`，原因见 [`deploy/README.md`](../README.md) |

`app` overlay 的算例：3 副本、`maxSurge: 0`、`tasks.concurrency=256`，不启用 Livecell，假定 `W_task` 为 256KiB。Task 四项 576MiB，Resident 两项 72MiB，HTTP 在途请求体、outbound、Event subscriber、Presence route 各 64MiB，topic 与 Fabric mailbox 各 16MiB，`ΣB` 合计 936MiB。代入得 `1.25 × (10 + 936 + 2 × 16 + 256 × 0.25)` MiB，约 1303MiB。

公式结果高于可给的 limit 时，有两个办法：一是调小上表中有配置键的预算，例如 `tasks.map.total_bytes` 与 `tasks.scheduled.bytes`，让 `ΣB` 落进 limit；二是调小 `tasks.concurrency`。不要只按空闲或稳态 RSS 设 limit，预算打满的那一刻正是负载最高的时候。

`requests.memory` 决定调度，按压测稳态 RSS 设置即可。CPU 不由框架上限推导：`requests.cpu` 按稳态负载设，`limits.cpu` 限制 Tokio worker 实际可用的核数，压测确认 p99 时延达标后再定。

### 副本数、HPA 与滚动

不提供 HPA。manifest 只写 `fabric.placement.expected_nodes`，放置 quorum 由它推出（`expected_nodes / 2 + 1`），两者都是启动时读取的静态值，HPA 改副本数时不会跟着变：扩出的副本让 quorum 不再是多数派，缩容则可能让放置面跌到 quorum 以下。改规模时同时改 `replicas` 与 expected_nodes，并按下文的滚动不变量检查。Deployment 拿不到 downward API 里的副本数，`split` 的 expected_nodes 又是两个 Deployment 之和，所以不从 `replicas` 自动注入，由 `kustomize-contract` 核对两者一致。

部署方自己加 HPA 时，副本区间必须让下文的滚动不变量在区间两端都成立：

| 约束 | 原因 |
|---|---|
| `maxReplicas + maxSurge < 2 × quorum` | 扩到上限并滚动时，不出现两组互不相交、各自满足 quorum 的成员 |
| `minReplicas - maxUnavailable >= quorum` | 缩到下限并滚动时，放置面不跌到 quorum 以下 |
| `fabric.placement.expected_nodes` 取 `maxReplicas` | 推出的 quorum 是上限规模的多数派；显式写 quorum 时启动期校验 `quorum * 2 > expected_nodes`；运行期超出时放置面按 `quorum_undersized` degraded |

例如 quorum 3（expected_nodes 取 4 或 5）时可行区间是 `minReplicas` 4（`maxUnavailable: 1`）到 `maxReplicas` 5（`maxSurge: 0`）。区间很窄，因为 quorum 是静态值。需要更大伸缩范围的部署按 `split` 的方式拆分：不托管 Resident 的 `public` workload 不改变放置候选集，但它仍是 Fabric 成员并计入成员数，扩缩前同样按上式检查。

滚动策略受一条静态不变量约束，由 `cargo xtask kustomize-contract` 强制，其中 quorum 按框架的同一规则取值（显式 `KXED__FABRIC__PLACEMENT__QUORUM` 优先，seeds 为空时取 1，否则 `expected_nodes / 2 + 1`）：同一 overlay 内 `2 × quorum > sum(replicas + maxSurge)`，且 `quorum > 1` 时 `sum(replicas) - sum(maxUnavailable) >= quorum`。发布流程用一次 apply 同时更新 overlay 内全部 Deployment 的 image，各 controller 并发滚动，所以下限按各 Deployment 的 `maxUnavailable` 之和计算。

`app` 是单 Deployment、3 副本、quorum 2，用 `maxUnavailable: 1` 与 `maxSurge: 0`：峰值 3 小于两个 quorum，最低 2 不低于 quorum。`maxSurge: 1` 会使峰值到 4，等于两个 quorum，不满足不变量。

`split` 是 2+2 副本、quorum 3，`public` 用 `maxUnavailable: 0` 与 `maxSurge: 1`，`background` 用 `maxUnavailable: 1` 与 `maxSurge: 0`：并发滚动时非 Terminating 节点在 3 到 5 之间，峰值 5 小于两个 quorum，最低 3 不低于 quorum，public 可服务副本始终不少于 2。两侧都用 `maxSurge: 1` 会让活节点冲到 6，两组不相交的 3 人组可以同时满足 quorum 并各自激活同一个 Resident；两侧都用 `maxUnavailable: 1` 会让活节点跌到 2，放置面在滚动期间 degraded。

PodDisruptionBudget 约束 node drain 这类自愿驱逐，滚动更新不受它约束，两者各自独立计算。`cargo xtask kustomize-contract` 要求单 workload overlay 的 `minAvailable` 等于 quorum：`app` 是 3 副本、quorum 2、`minAvailable: 2`，一次 drain 只能驱逐一个 Pod，剩余 2 个仍达到 quorum，替换 Pod 有时间调度和 ready，Resident 放置面不 degraded，`/readyz` 不返回 503。N=1 rollback overlay 用 `minAvailable: 1`。`split` 的两个 PodDisruptionBudget 各自只保证本 workload 保留一个副本，同时 drain 两种 workload 各一个节点会使活节点降到 2，低于 quorum 3；对 `split` 一次只 drain 一个节点，等替换 Pod ready 后再继续。滚动更新与 node drain 同时进行时，两者的不可用 Pod 会叠加，同样要错开执行。依赖断连或放置面 degraded 使全部 Pod NotReady 时，PDB 默认的 `IfHealthyBudget` 不允许驱逐 NotReady 的 Pod，node drain 会一直等待；这些 Pod 仍是 Fabric 成员并计入 quorum，所以不改成 `AlwaysAllow`：先恢复依赖，或逐个确认剩余成员仍达到 quorum 后手动删除 Pod。

该不变量不计入已收到 SIGTERM 但仍在 gossip 里的 Terminating Pod，因为 Deployment controller 只保证非 Terminating 的 Pod 数不超过 `replicas + maxSurge`。这一段尾项由运行期的 `kxed_fabric_placement_quorum_undersized` 与 `KxedPlacementQuorumUndersized` 告警兜底。Terminating Pod 收到 SIGTERM 后广播 Departing，各成员见过的活节点高水位随之回落，正常滚动结束后告警自行熄灭；被 SIGKILL 或 OOMKill 的 Pod 不发 Departing，rollout 完成后由应用调用一次 `Running::reset_fabric_peak_live_nodes()`，或逐个重启 Pod，见 [`deploy/observability`](../observability/README.md)。

`app` 这套滚动顺序（逐个副本先摘除再 SIGTERM，退出后同位替换）的进程侧行为由 `cargo xtask shutdown-load` 在本机三个 full-backend 进程上运行：全程负载只见 200，被替换进程 20 秒内以 0 退出，替换前提交的持久 Task 全部成功。它用进程内列表代替 Service endpoint，不覆盖 kube-proxy 与 Ingress 的摘除传播、探针周期和调度。真实集群上的同一顺序由 `cargo xtask k8s-rolling` 运行：它构建 image，创建独占的单节点 kind 集群 `kxed-rolling`（宿主端口映射到 NodePort，不改动默认 kubeconfig），用 `kustomize-prepare` 准备 PostgreSQL、Redis 与 Secret 后原样 apply 本目录的 `app`，宿主经 NodePort 持续请求并提交持久 Task 时执行 `kubectl rollout restart deployment/kxed`；要求全部请求为 200、持久 Task 全部成功、旧 Pod 退出码 0 且从删除请求到退出落在 preStop 与 `terminationGracePeriodSeconds` 之间、EndpointSlice 摘除早于 preStop 结束，结束或失败都删除集群。两者的代表范围见 [可靠性场景的停机、滚动发布与新旧版本混跑](../../docs/RELIABILITY.md#停机滚动发布与新旧版本混跑)。

滚动更新只适用于 wire 兼容的 release。跨越 Fabric Hello version（见 [Fabric 传输](../../docs/FABRIC-TRANSPORT.md)）或其他不兼容 wire 变更时，新旧 Pod 之间建不成 session：第一个新 Pod 连不上任何旧 Pod，冷启动时放置面从未收敛，`/readyz` 一直返回 503，rollout 停在第一个 Pod 直到 `progressDeadlineSeconds`。这类 release 必须整批替换：在停服窗口内先把 overlay 内全部 Deployment 缩到 0，等旧 Pod 全部退出，再 apply 新 overlay，由它恢复副本数。版本不一致时两侧都写 warn 日志并累加 `kxed_fabric_hello_version_mismatch_total`，rollout 卡住时先查这个计数。

Task 执行信封格式（`ENVELOPE_FORMAT`）变化同样必须整批替换，但不触发上面的自我保护：新旧 Pod 能组成集群、`/readyz` 照常 200，rollout 会一路走完，混跑期间旧 Pod 领到新格式的 Task 记录不执行，这些 Task 一直等待；新 Pod 照常读前一个格式。这类 release 先让待执行与重试中的 Task 跑完，再按上面的命令整批替换；判断依据见 [deploy 的回退表](../README.md#回退到上一版-binary)。滚动中出现这种情况时，`kxed_task_unexplained_records_total{outcome="foreign_format"}` 持续增长、告警 `KxedTaskForeignFormatReleased` 成立，error 日志写明记录与本进程的格式号。

新旧版本混跑由 `cargo xtask upgrade-mix` 在本机 docker 上验证：上一份收口 revision 与 HEAD 的 full-backend image 共用一份 SQLite Task 库，`HELLO_VERSION` 与 `ENVELOPE_FORMAT` 都相同时逐台替换；Hello 不同时确认新进程报出版本不一致且一直不就绪后整批替换；只有信封格式不同时先让在途 Task 跑完再整批替换。判据与代表范围见 RELIABILITY 的 [停机、滚动发布与新旧版本混跑](../../docs/RELIABILITY.md#停机滚动发布与新旧版本混跑)。

```bash
kubectl -n kxed scale deployment -l app.kubernetes.io/name=kxed-example-full-backend --replicas=0
kubectl -n kxed wait --for=delete pod -l app.kubernetes.io/name=kxed-example-full-backend --timeout=60s
kubectl apply -k "$selected_overlay"
```

Task 接纳成功表示已提交到配置的数据源。Task、未到期的 At/After、Cron 计划以及 MapReduce 图状态保存在数据库，进程退出不会取消尚未到期的任务。退出窗口耗尽或 Pod 故障后，其他合格实例在租约到期后接管；handler 按至少一次执行设计，业务副作用必须幂等。新 binary 必须继续注册存储中尚未完成的任务版本。业务数据库提交与 Task 提交需要原子性时使用 outbox，Pod rollout 本身不能提供该原子性。

## 副本分散与成员身份

PodDisruptionBudget 只约束 node drain 这类自愿驱逐，挡不住节点故障。两个副本落在同一节点时，这个节点故障会一次带走两个成员：`app` 的 3 副本、quorum 2 只剩 1 个成员，放置面失去 quorum，Resident 调用返回 `Unavailable`，`/readyz` 返回 503。因此三个 Deployment 都声明两条 `topologySpreadConstraints`：按 `kubernetes.io/hostname`、`maxSkew: 1`、`DoNotSchedule` 强制每个节点至多比其他节点多一个副本；按 `topology.kubernetes.io/zone`、`ScheduleAnyway` 尽量跨可用区。`labelSelector` 选中本 Deployment 的 name 与 component 标签，`matchLabelKeys: [pod-template-hash]` 让滚动更新时新旧 ReplicaSet 分别计算分布。节点数少于副本数时，按 hostname 的约束仍可满足（每个节点多放一个），单节点 kind 只有一个拓扑域，偏差恒为 0。`kustomize-contract` 要求副本数大于 1 的 Deployment 带上按 hostname 的这条约束。

每个 Deployment 写出 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES`，取值是 overlay 内的稳态副本总数：`app` 为 `3`，`split` 的两个 Deployment 都是 `4`，`rollback` 为 `1`。框架由它推出 quorum，manifest 不另写 `KXED__FABRIC__PLACEMENT__QUORUM`（`tests/deploy/static.sh` 拒绝这个键），扩缩容只改 `replicas` 与这一个值；`kustomize-contract` 要求它等于各 Deployment `replicas` 之和且 `2 × quorum > expected_nodes >= quorum`。

manifest 不写显式的 `fabric.node_id` 与 `fabric.generation`：Pod 不是稳定身份，也没有严格递增的 generation 来源，每次启动生成新的 identity 是正确语义。因此 Resident 的 `kxed_placement_unstable_identity` 在这些 Pod 上为 1 是预期内的，不需要处理。

## 回到 N=1

回到 N=1 只改副本数与 seeds，binary、业务 API 和 feature 都不变；换回上一版 binary 是另一件事，见 [`deploy/README.md`](../README.md#数据层运维)。选择与当前入口一致的 rollback overlay；三者都渲染一个默认 capability 的 `app` Deployment，固定 `replicas: 1`、把 `KXED__FABRIC__SEEDS` 设为空值（quorum 因此为 `1`），并把 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES` 设为 `1`：

| 当前入口 | rollback overlay |
|---|---|
| 无公网入口 | `deploy/k8s/rollback/app` |
| Gateway API | `deploy/k8s/rollback/gateway-api` |
| Ingress 加 L4 Service | `deploy/k8s/rollback/ingress` |

```bash
rollback_overlay=deploy/k8s/rollback/gateway-api
```

把变量改为表中唯一一个匹配目录。把所选 rollback overlay 保持为声明式来源；重新 apply 普通 overlay 会恢复它的副本数和 mesh seed。生产环境先按本页 image 流程，把会使用的 rollback overlay 固定到当前 release digest。

当前是 `app` 时直接 apply 最终 overlay。rollback overlay 用 `maxSurge: 0` 与 `maxUnavailable: 1`，避免 quorum 为 1 的新 Pod 与 quorum 为 2 的旧 Pod 同时存活后各自激活同一个 Resident；代价是 Deployment controller 先终止全部旧 Pod，再创建唯一的新 `app` Pod。从旧 Pod 移出 endpoint 到新 Pod ready 之间，`kxed-http`、`kxed-tcp`、`kxed-udp` 没有 endpoint，HTTP 请求失败，已建立的 WebSocket、TCP、UDP 连接断开，需要拉取 image 时窗口更长。因此在停服窗口内执行，或先从外部负载均衡器和 DNS 摘除流量：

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
  -l app.kubernetes.io/name=kxed-example-full-backend \
  --timeout=120s
test -z "$(kubectl -n kxed get pod \
  -l app.kubernetes.io/name=kxed-example-full-backend \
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

## 执行运维命令

在一个运行中的 Pod 里用 `kubectl exec` 执行，命令进程继承这个 Pod 的环境变量、Secret 挂载与工作目录，读到的配置与存储就是它的：

```bash
pod_name="$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}')"
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend about
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend task dead list --json
kubectl -n kxed exec "$pod_name" -- /usr/local/bin/kxed-example-full-backend stat --remote 127.0.0.1:9090 --cluster
```

`kubectl exec` 不经 image 的 `ENTRYPOINT`，不跑预检。命令进程算在这个容器的内存 limit 里，启动档命令会再启动一遍全部 plugin，limit 紧时选负载低的 Pod。不带 `-it` 时没有终端，破坏性命令要带 `--force`；要看确认提示就写 `kubectl exec -it`。split 拓扑下 Task 与 Cron 的命令在任一组的 Pod 里执行都读同一份共享存储。命令清单见 [运维命令](../../docs/guide/09-commands.md#内建命令)。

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
pod_name="$(kubectl -n kxed get pod -l app.kubernetes.io/name=kxed-example-full-backend --field-selector=status.phase=Running -o jsonpath='{.items[0].metadata.name}')"
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:9090/healthz
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:9090/readyz
kubectl -n kxed exec "$pod_name" -- curl --fail --silent http://127.0.0.1:9090/metrics | grep '^kxed_ready '
kubectl -n kxed get deployment \
  -o jsonpath='{range .items[*]}{.metadata.name}{" "}{.spec.template.spec.terminationGracePeriodSeconds}{"\n"}{end}'
```

生产的第一条命令必须只输出带 `@sha256:` 的 image，最后一条必须全部输出 `25`。Gateway 或 Ingress 的公网地址请求 `/metrics`、`/healthz`、`/readyz` 必须返回 403 或 404；Pod 内经 `9090` 请求必须返回完整指标，业务端口 `8080` 对这三个路径返回 404。
