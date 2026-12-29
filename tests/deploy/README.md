# 验证部署清单

先运行静态检查，再按目标平台测试容器、代理或 Kubernetes 控制器。清单通过后，仍需在目标环境核对就绪状态和网络可达性。

## 1. 静态契约门禁（`static.sh`）

在仓库根目录选择一种方式。都需要 Bash、`kubectl`、Cargo 和 `rg`，无需云账号。脚本逐项输出 `PASS`、`FAIL` 或 `SKIP`，退出码 0 时仍要确认是否跳过了要验的项目。

| 条件 | 命令 |
| --- | --- |
| 仅用本机工具，跳过容器专用检查 | `tests/deploy/static.sh` |
| 启用容器检查和缺失工具的替代镜像 | `KXED_DEPLOY_DOCKER=1 tests/deploy/static.sh` |
| 只执行发布门禁中的部署静态步骤 | `cargo xtask release --only deploy-static` |

`promtool`、`kubeconform`、`systemd-analyze` 和 Caddy 优先用本机工具。`nginx -t` 只在启用 Docker 时运行。`shellcheck` 与 `yamllint` 需要本机安装，缺失时仍会跳过。若要验证 Caddy 格式，还需本机的 `caddy fmt`。

容器使用固定镜像摘要。直接运行脚本时，用环境变量 `KXED_SERVICES_REGISTRY` 指定 Docker Hub 镜像前缀。[发布门禁](../../tools/xtask/src/gate/deploy_static.rs)会开启 Docker，并转交镜像源配置。

| 检查模块 | 核心核对项 |
| --- | --- |
| Kustomize 与拓扑不变量 | 渲染 `template`、`app`、`split` 与两阶段 `rollback`：强制 30s 退出窗口、无 `preStop`、非 root 只读根文件系统、私网隔离运维端口、PSK 仅经 Secret/配置卷注入，以及多数派滚动不变量 `2 × quorum > sum(replicas + maxSurge)` 且 `sum(replicas) - sum(maxUnavailable) >= quorum` |
| EC2 与 systemd | `xtask ec2-env-contract` 检查环境预设和代理句柄上限。命令与服务共用沙箱，服务另查启动预检、`RestartPreventExitStatus=78` 和 `WatchdogSec=30s` |
| `static-proxy.sh` | 核对 NGINX、Caddy 与 Ingress 的端口、缓冲、停机时限和上游空闲超时。EC2 的 NGINX 与 Caddy 对公网 `/metrics` 返回 404，并把 `/readyz` 转发到私网 9090。Traefik 每客户端并发上限 256，上游空闲超时 20 秒 |
| `static-entrypoint.sh` | 用替身二进制验证容器入口：服务启动前预检透传全局选项、运维命令与 `--help` 跳过预检、服务模式误传 `--json`/`--color` 以退出码 64 拦截 |
| `static-observability.sh` | 调用 `promtool` 校验 `prometheus-*.yaml` 告警规则与单测，校验 Grafana 看板 JSON |
| `static-manifests.sh` | 核对镜像 digest 与 Compose 一致、Dockerfile 工具链对齐 `rust-toolchain.toml` 且带 `--locked`、不暴露 `9090`、通用模板零硬编码安全配置且 `.dockerignore` 排除本地配置与库文件 |

`static.sh` 还会给私网指标断言一组对不上的指标，确认它输出 `FAIL`。

Compose 拓扑单独跑 `cargo xtask compose-contract`。运行[Compose 校验脚本](../../deploy/compose/validate.sh)可一并检查 Compose 渲染结果。若某个 Kustomize 变体失败，可单独渲染并将内容传给相同的约束检查。

```bash
kubectl kustomize deploy/k8s/split | cargo xtask kustomize-contract deploy/k8s/split
```

## 2. Kubernetes Schema 与真实控制器验证

内置 Kubernetes 资源由 `kubeconform` 校验。Gateway API 与 Envoy Gateway 的 CRD 需要在临时 kind 集群安装，然后执行服务端 dry-run。脚本只接受 `kind-kxed-schema` 上下文。先确认 `kind get clusters` 中没有同名集群，并只清理本次创建的集群。

```bash
kind create cluster --name kxed-schema
kubectl --context kind-kxed-schema apply -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.1/standard-install.yaml
kubectl --context kind-kxed-schema apply --server-side -f https://github.com/envoyproxy/gateway/releases/download/v1.9.0/envoy-gateway-crds.yaml
KXED_TEST_DEPLOY_SCHEMA_CONTEXT=kind-kxed-schema tests/deploy/gateway-api-server-dry-run.sh
kind delete cluster --name kxed-schema
```

[控制器测试](../../tools/xtask/src/k8s_runtime/cluster.rs)会先删除同名 kind 集群，再建立测试集群。使用独占的本机 Docker 环境，确认集群名未被其他工作占用。测试使用临时 kubeconfig，失败时先输出诊断，结束时尝试清理。中断后用 `kind get clusters` 核对是否有残留。

| 命令 | 占用的 kind 集群名 | 覆盖范围 |
| --- | --- | --- |
| `cargo xtask k8s-runtime gateway` | `kxed-runtime` | Gateway API v1.6.1 与 Envoy Gateway v1.9.0 |
| `cargo xtask k8s-runtime ingress` | `kxed-ingress-runtime` | Traefik chart 42.4.2 |
| `cargo xtask k8s-runtime` 或追加 `all` | 依次使用上述两个集群名 | 同发布门禁的 `k8s-runtime` 步骤 |
| `cargo xtask k8s-rolling` | `kxed-rolling`，也会先删除同名集群 | [带负载的滚动重启](../../tools/xtask/src/k8s_rolling/mod.rs)，单独运行 |

`k8s-runtime` 检查以下行为。

| 验证维度 | 检查内容 |
| --- | --- |
| 拓扑演进与切换 | 依次切换 `app`、`split` 与两阶段 `rollback`，经 `wait-app-endpoints.sh` 确认三类 EndpointSlice 收敛后再前台级联清理旧工作负载 |
| 全协议与鉴权互通 | `protocol-smoke` 验证匿名回 401、越权回 403，合法 JWT 跑通 HTTP、WS、TCP、UDP、Task 及 `public -> background -> public` 跨 Pod 事件回推 |
| 运维隔离与网络策略 | 经 `port-forward` 核对后台 Pod 私网指标增长且公网访问运维路径回 404；摘除入口命名空间 `kxed.io/http-ingress=true` 标签阻断流量，恢复后复通 |
| 连接限额与长连保持 | Traefik Ingress 路径实测单来源第 257 条 WebSocket 升级精确回 429，且空闲连接保持 200 秒不断线 |

## 3. 容器与 EC2 代理运行冒烟

在支持 Docker 的宿主机上构建本地 `kxed-full-backend:local` 镜像。下面的版本提取还需要 `jq`。两个脚本分别验证容器与反向代理行为，不会连接云端 EC2 实例。

```bash
docker build -f examples/full-backend/Dockerfile \
  --build-arg KXED_REVISION="$(git rev-parse HEAD)" \
  --build-arg KXED_VERSION="$(cargo metadata --locked --no-deps --format-version 1 | jq -r '.packages[] | select(.name == "kxed") | .version')" \
  -t kxed-full-backend:local .
tests/deploy/container-smoke.sh
tests/deploy/ec2-proxy-smoke.sh
```

| 脚本 | 运行约束与配置 | 核心验收断言 |
| --- | --- | --- |
| `container-smoke.sh` | 非 root、只读根文件系统、零 Linux capability（支持 `KXED_IMAGE` 覆盖镜像名） | 业务 `8080` 全协议互通且屏蔽探针；私网 `9090` 指标覆盖看板与告警；一次性容器 `about/task --json` 输出纯净；`--env staging` 切换正常且缺失环境报错；SIGTERM 20s 内 0 退出 |
| `ec2-proxy-smoke.sh` | 同容器网络命名空间内分别组合应用与真实 NGINX（HTTP/WS + stream TCP/UDP）及 Caddy（HTTP/WS + 直连 TCP/UDP） | 端口零冲突、全协议往返成功、私网 `9090` 就绪转发正常、优雅停机及 `split` 公开角色预设健康检查通过 |
