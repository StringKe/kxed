# 部署验证

`static.sh` 不创建云资源。它检查以下内容：

- 用 Kustomize 渲染和 parsed-object 合同逐项检查 template、app、split、两阶段 N=1 rollback、capability 开关、probe、`/bin/sleep` preStop 加 20s 进程退出窗口的宽限期、非 root 容器、只读 root filesystem、私网 Fabric、Pod metrics、PodDisruptionBudget、Ingress L4 Service，以及 Gateway API 的 HTTP、TCP、UDP listener 和 Route。
- 运维端口只走私网；所有 overlay 都配置独立运维端口，公开路由不得发布 `/healthz`、`/readyz`。
- `fabric.psk` 只经 Secret 或配置目录引用，deploy 下任何资产都不得出现带取值的 `KXED__FABRIC__PSK`。
- 滚动策略与放置 quorum 的静态不变量：`2 × quorum > sum(replicas + maxSurge)`，且 `quorum > 1` 时 `sum(replicas) - sum(maxUnavailable) >= quorum`。quorum 与框架同一规则推出：显式 `KXED__FABRIC__PLACEMENT__QUORUM` 优先，seeds 为空时取 1，否则 `expected_nodes / 2 + 1`；k8s 与 EC2 门禁共用这一个函数。
- 每个 Deployment 的 `fabric.placement.expected_nodes` 等于 overlay 的稳态副本总数且 quorum 是它的多数派；`KXED__FABRIC__PSK_ACCEPT` 同样只能来自 Secret 引用；多副本 Deployment 带按 `kubernetes.io/hostname` 分散的 `topologySpreadConstraints`；full-backend 的每个 Deployment 设 `KXED__SESSION__COOKIE__SECURE=true` 与按拓扑取值的 `KXED__SECURITY__TRUSTED_PROXY__POLICY`，通用基座 `deploy/k8s/template` 反过来不得带这两个键，也不得带具名 TCP、UDP 监听、业务端口与 `kxed-tcp`、`kxed-udp` Service。
- 通过 Rust xtask 的 `ec2-env-contract` 解析 EC2 env preset，验证 proxy fd 上限、YAML、systemd 和 Dockerfile。

`static.sh` 自己核对 `deploy/ec2/kxed-command.sh` 传给 `systemd-run` 的属性与 `kxed.service` 逐项相同、`--pty` 与 `--pipe` 两个开关都在，`kxed.service` 的预检写在 `ExecStart` 里并带 `RestartPreventExitStatus=78`，并 source 五个分文件：`local-tool.sh` 判定本机工具能否运行；`static-proxy.sh` 检查入口代理；`static-entrypoint.sh` 用记录调用参数的替身 binary 逐条运行 full-backend 的入口脚本，核对启动服务时预检与启动拿到同一组全局选项、运维命令与 `--help` 不预检、预检失败时不启动、启动服务时带 `--json` 或 `--color` 以 64 退出且一次调用都不发生；`static-observability.sh` 用 promtool 校验 `deploy/observability/prometheus-*.yaml` 的全部规则文件与单测、解析 Grafana dashboard；`static-manifests.sh` 检查脚本里按 digest 固定的镜像与 compose 引用一致、Dockerfile 里的 Cargo 命令带 `--locked`、Dockerfile 的 OCI LABEL 与 `FROM rust:<rust-toolchain.toml 的 channel>-bookworm@`、自有应用模板 `deploy/template/Dockerfile` 的同一工具链版本、`--locked` 与三处 cache mount、模板不以 `ENV` 写 `KXED__SECURITY__TRUSTED_PROXY__POLICY` 而只在预检那条 `RUN` 里临时带 `peer`、模板旁有排除 `.git`、`target`、`kxed-tasks.sqlite*`、`.env*` 与 `config/environments/local` 的 `deploy/template/.dockerignore`、各示例随 `COPY config` 进镜像的 `config/security.toml` 不写 `trusted_proxy.policy`、两份 Dockerfile 都不 `EXPOSE 9090`、production overlay 的 `secure = true`、full-backend 的每个 kxed 容器写出 `KXED__SECURITY__TRUSTED_PROXY__POLICY` 而 Compose 与 Kubernetes 两份通用模板不带任何 `security`、`session`、`auth` 键，以及设置了非空 `KXED__FABRIC__SEEDS` 的 compose、k8s、EC2 清单都写出 `EXPECTED_NODES`、全部清单都不另写 `KXED__FABRIC__PLACEMENT__QUORUM`。

promtool、kubeconform、Caddy 与 `systemd-analyze` 在本机能运行时直接运行，否则在 `KXED_DEPLOY_DOCKER=1` 时走按 digest 固定的容器；shellcheck 与 yamllint 只在本机能运行时运行。是否能运行由 `local-tool.sh` 实际执行一次版本命令判定，版本管理器没选版本的 shim 在 PATH 里也按缺失处理；NGINX 仅在 `KXED_DEPLOY_DOCKER=1` 的容器路径校验。本机条件都不满足的项输出 SKIP。Docker `--env-file` 消费这些 env preset 的真实 proxy 冒烟在 `ec2-proxy-smoke.sh`。Compose 契约只由 `deploy/compose/validate.sh` 校验，`static.sh` 不调用它，两者按门禁顺序各跑一次。

YAML 解析、Kustomize 合同和全协议 client 均由 Rust `xtask` 提供。Shell 只编排 kubectl、Docker、proxy 等外部进程，不再调用仓库内 Python 或 Ruby 驱动。

```bash
tests/deploy/static.sh
```

`protocol-smoke` 必须收到 `--jwt-key-file`，用与被测进程相同的签名密钥签发 operator 和普通用户 JWT：先经公网入口确认匿名请求对 `/push`、`/broadcast`、`/compute`、`/jobs` 与 `/ws` 握手得到 401、普通用户 token 对前四者得到 403，再用用户 token 建立 WebSocket（uid 取 JWT subject）、用 operator token 走完整协议路径。compose、container、EC2 proxy 与 k8s 脚本分别从本次生成的 secret、随机密钥或 `kxed-resources` Secret 取密钥。image 以 production 运行，同样不带 session cookie 密钥，compose `n1`/`nginx`/`caddy`、container 与 EC2 proxy 脚本每次另生成随机 cookie 密钥并经环境注入。

`static.sh` 还用失配的 split metrics 样本调用 `k8s-runtime-common.sh` 的私网 metrics 断言，要求它以非零退出并输出指名失配指标的 `FAIL` 行；kind runtime 脚本复用同一断言。

本机零环境进程门禁直接复用 Rust `protocol-smoke` 的完整协议路径（使用 local overlay 的演示密钥），并额外验证默认 Fabric 端口、单节点 metrics 和两个 example 的 SIGTERM 退出：

```bash
cargo xtask default-process-smoke
```

设置 `KXED_DEPLOY_DOCKER=1` 时用容器额外校验 stock Caddy、带 stream 的官方 NGINX，以及 Kubernetes schema；没有 systemd 的主机（如 macOS）同样经容器运行 `systemd-analyze verify`。`tests/deploy/*.sh` 里的 `*_image` 必须按 digest 固定，与 compose 同仓库的镜像还必须和 compose 的引用逐字一致，compose 升级后 `static.sh` 会要求同步脚本。Docker Hub 上的镜像（Caddy、NGINX、Prometheus 的 promtool）经 `docker-hub.sh` 按 `KXED_SERVICES_REGISTRY` 拼出拉取地址，缺省 `docker.io`，与仓库根 `compose.yaml` 的测试服务同一个变量；digest 不变，镜像源返回的是同一份内容。`cargo xtask release --only deploy-static` 从仓库根 `.env` 读这个变量，进程环境里已设时以进程环境为准；直接运行脚本时自己导出：

```bash
KXED_DEPLOY_DOCKER=1 tests/deploy/static.sh
KXED_SERVICES_REGISTRY=pkg.example.com/dockerhub KXED_DEPLOY_DOCKER=1 tests/deploy/static.sh
```

`ec2-proxy-smoke.sh` 的 Caddy 与 NGINX 同样按这个变量拉取；`deploy/compose/smoke.sh` 把拓扑里按 digest 固定的第三方镜像经临时 override 换成镜像源地址，`compose.yaml` 本身保持官方名。`cargo xtask verify-all` 运行这两个脚本时与 `deploy-static` 一样在进程环境没有该变量时读仓库根 `.env`。

`kubeconform` 显式跳过 `GatewayClass`、`Gateway`、`HTTPRoute`、`TCPRoute`、`UDPRoute` 和 Envoy Gateway 的 `ClientTrafficPolicy`、`BackendTrafficPolicy`，严格验证 Deployment、Service、Ingress、NetworkPolicy 等内置资源，不把缺失的第三方 schema 当成 Gateway API 证据。Gateway API 资源另用临时 kind 集群做 server-side dry-run：安装固定的 Gateway API v1.6.1 Standard CRD 与 Envoy Gateway v1.9.0 CRD 后运行 `gateway-api-server-dry-run.sh`，错误的 Route apiVersion 或字段会由 Kubernetes API server 拒绝。真实部署还必须检查 controller 写入的 `Accepted`、`ResolvedRefs`、`Programmed` condition；schema 验证不能替代这些运行时证据。

```bash
kind create cluster --name kxed-schema
kubectl --context kind-kxed-schema apply -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.1/standard-install.yaml
kubectl --context kind-kxed-schema apply --server-side -f https://github.com/envoyproxy/gateway/releases/download/v1.9.0/envoy-gateway-crds.yaml
KXED_TEST_DEPLOY_SCHEMA_CONTEXT=kind-kxed-schema tests/deploy/gateway-api-server-dry-run.sh
kind delete cluster --name kxed-schema
```

`gateway-api-runtime.sh` 针对显式指定的单节点 kind context，检查 kxed rollout、GatewayClass、三种 listener、三条 Route 和 Envoy 生成的 NodePort，然后通过 Envoy 数据面验证 HTTP、WebSocket、TCP、UDP。

- 协议流程还会保持 WebSocket uid 在线，从 HTTP 提交 Task，并要求 Task 产生的 Event push 回该连接；split 因此会真实经过 `public -> background -> public`。
- app 与 split 的 public Pod 都只在 `9090` 提供 `/healthz`、`/readyz`、`/metrics`。脚本用 `kubectl port-forward` 把对外服务的 Deployment 的 `9090` 接到本机 loopback，经 `--management-host` 与 `--management-port` 检查 readiness 与 metrics，并要求数据面上这三个路径返回 404；Gateway 与 Ingress 不发布这三个路径，404 来自路由未匹配。
- 完整运行验证用 Gateway API v1.6.1、Envoy Gateway v1.9.0 和实际 full-backend image 依次验证普通 app、split preset，以及先启动 app 再切换 Service 的两阶段 N=1 rollback。
- 最终 selector 更新后，`wait-app-endpoints.sh` 要求 HTTP、TCP、UDP 三个 EndpointSlice 都只指向唯一 ready app Pod，旧 workload 才能以前台级联方式删除。

按 [`deploy/k8s`](../../deploy/k8s/README.md) 在名为 `kxed-runtime` 的单节点 kind 集群安装 controller 并 load image 后运行：

```bash
export KXED_TEST_DEPLOY_RUNTIME_CONTEXT=kind-kxed-runtime
cargo run --locked --quiet -p xtask -- kustomize-prepare "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT"
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" apply -k deploy/k8s/gateway-api/app
tests/deploy/gateway-api-runtime.sh
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" -n kxed delete deployment/kxed poddisruptionbudget/kxed --cascade=foreground --wait=true
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" apply -k deploy/k8s/split
tests/deploy/gateway-api-runtime.sh
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" apply -k deploy/k8s/rollback/stage-app
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" -n kxed rollout status deployment/kxed --timeout=180s
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" apply -k deploy/k8s/rollback/gateway-api
tests/deploy/wait-app-endpoints.sh
kubectl --context "$KXED_TEST_DEPLOY_RUNTIME_CONTEXT" -n kxed delete deployment/kxed-public deployment/kxed-background poddisruptionbudget/kxed-public poddisruptionbudget/kxed-background --ignore-not-found --cascade=foreground --wait=true
tests/deploy/gateway-api-runtime.sh
```

`ingress-runtime.sh` 使用同一套 Fabric、业务协议和私网 metrics 门禁。HTTP 与 WebSocket 经固定 ingress-nginx controller 的 NodePort，业务 TCP、UDP 经两个 `LoadBalancer` Service 的 NodePort。controller 固定为 `v1.15.1` 的官方 kind manifest，安装方式见 [`deploy/k8s`](../../deploy/k8s/README.md)。app、split 与 staged N=1 rollback 的顺序与上面相同，overlay 换成 `deploy/k8s/ingress/app`、`deploy/k8s/ingress/split` 和 `deploy/k8s/rollback/ingress`，每一步用下面的命令验证。这些 overlay 与 Gateway API overlay 都引入 forwarded-headers component，8080 只放行带 `kxed.io/http-ingress=true` 标签的 namespace；两个脚本开头分别给 `ingress-nginx` 与 `envoy-gateway-system` 打上这个标签：

```bash
KXED_TEST_DEPLOY_RUNTIME_CONTEXT=kind-kxed-ingress-runtime \
  tests/deploy/ingress-runtime.sh
```

## Container 运行验证

从仓库根目录构建 image，然后执行完整公网协议和退出冒烟。`KXED_REVISION` 进入 `kxed_build_info` 与 `org.opencontainers.image.revision`，`KXED_VERSION` 进入 `org.opencontainers.image.version`：

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
```

脚本以随机 loopback host port 启动只读、无 Linux capability、禁止 privilege escalation 的容器，同时发布业务端口 `8080` 与运维端口 `9090`，验证 HTTP、WebSocket、`u32le` TCP、UDP、Event、immediate/delayed Task、MapReduce、push 和 core metrics，并要求 `8080` 对 `/healthz`、`/readyz`、`/metrics` 返回 404，再从 `9090` 抓取 `/metrics`，要求 `deploy/observability/grafana-kxed.json` 与 `prometheus-service.yaml` 引用的每个 `kxed_*` 指标都有 `# TYPE` 行。服务运行期间用带同一份环境与卷的一次性容器执行 `about --json`、`task list --json` 与 `task dead list --json`，要求退出 0 且 stdout 只有一份 JSON 文档、不含预检报告。随后发送 SIGTERM 并要求进程在 20s 内以 code 0 退出。最后验证 `--env`：挂载一份 staging overlay，以 `serve --env staging` 与 `--env staging` 各启动一次，要求预检报告的环境是 staging 而不是 image 的 production；`serve --env missing` 要求预检自己以 78 失败。用其他tag时设置`KXED_IMAGE`：

```bash
KXED_IMAGE=kxed-full-backend:ci \
  tests/deploy/container-smoke.sh
```

EC2 proxy 冒烟会在同一个容器 network namespace 并行启动应用和真实 proxy。NGINX 路径验证独立 upstream/public bind 不冲突，并让 HTTP、WebSocket、TCP、UDP 全部经过 NGINX；stock Caddy 路径验证 HTTP、WebSocket reverse proxy 与直接业务 TCP、UDP 可以同时工作。两条路径也会验证 Task -> Event push 和应用 SIGTERM，readiness 经代理 `80` 端口转到 loopback `9090` 读取。随后用 split public preset（覆盖为空 seeds，并把 session、cache 与限流后端改成 `memory`、在 `fabric.allow_process_local` 里承认这三项，不配置 `redis.url`，不依赖 Redis；这一步只验证代理与端口，不验证 preset 自带的 Redis 后端）分别启动 NGINX 与 Caddy，要求代理的 `80` 端口从 loopback `9090` 读到 `/readyz`，且业务 HTTP 没有被代理判为不健康：

```bash
tests/deploy/ec2-proxy-smoke.sh
```
