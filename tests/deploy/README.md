# 部署验证

本目录维护 `deploy/` 下 Compose、EC2、Kubernetes 与容器镜像资产的静态契约检查与真实控制器运行时冒烟，入口为 `tests/deploy/static.sh`、`cargo xtask k8s-runtime` 及两个容器与代理冒烟脚本。YAML 解析、Kustomize 审计与协议压测均由 Rust `xtask` 执行，Shell 脚本只编排外部容器与代理进程。

## 1. 静态契约门禁（`static.sh`）

`tests/deploy/static.sh` 无需云账号即可本地校验全部部署清单。设置 `KXED_DEPLOY_DOCKER=1` 时自动通过固定 digest 容器运行本机缺失的 `promtool`、`kubeconform`、`systemd-analyze`、Caddy 与 NGINX（支持从 `.env` 读取 `KXED_SERVICES_REGISTRY` 镜像前缀）：

```bash
tests/deploy/static.sh
KXED_DEPLOY_DOCKER=1 tests/deploy/static.sh
```

| 检查模块 | 核心核对项 |
| --- | --- |
| Kustomize 与拓扑不变量 | 渲染 `template`、`app`、`split` 与两阶段 `rollback`：强制 30s 退出窗口、无 `preStop`、非 root 只读根文件系统、私网隔离运维端口、PSK 仅经 Secret/配置卷注入，以及多数派滚动不变量 `2 × quorum > sum(replicas + maxSurge)` 且 `sum(replicas) - sum(maxUnavailable) >= quorum` |
| EC2 与 systemd 契约 | 调用 `xtask ec2-env-contract` 校验环境预设与代理句柄上限；核对 `kxed-command.sh` 的 `systemd-run` 沙箱与 `kxed.service` 对齐，且具备 `ExecStart` 预检与 `RestartPreventExitStatus=78` |
| `static-proxy.sh` | 校验 NGINX 与 Caddy 配置语法、转发头清理及公网入口屏蔽 `/metrics`、`/healthz`、`/readyz` |
| `static-entrypoint.sh` | 用替身二进制验证容器入口：服务启动前预检透传全局选项、运维命令与 `--help` 跳过预检、服务模式误传 `--json`/`--color` 以退出码 64 拦截 |
| `static-observability.sh` | 调用 `promtool` 校验 `prometheus-*.yaml` 告警规则与单测，校验 Grafana 看板 JSON，并用失配指标反向验证私网指标断言必定输出 `FAIL` |
| `static-manifests.sh` | 核对镜像 digest 与 Compose 一致、Dockerfile 工具链对齐 `rust-toolchain.toml` 且带 `--locked`、不暴露 `9090`、通用模板零硬编码安全配置且 `.dockerignore` 排除本地配置与库文件 |

Compose 拓扑契约另由 `deploy/compose/validate.sh` 独立校验。

## 2. Kubernetes Schema 与真实控制器验证

内置 K8s 资源由 `kubeconform` 校验；Gateway API 与 Envoy Gateway 第三方 CRD 可在临时 kind 集群执行服务端 dry-run：

```bash
kind create cluster --name kxed-schema
kubectl --context kind-kxed-schema apply -f https://github.com/kubernetes-sigs/gateway-api/releases/download/v1.6.1/standard-install.yaml
kubectl --context kind-kxed-schema apply --server-side -f https://github.com/envoyproxy/gateway/releases/download/v1.9.0/envoy-gateway-crds.yaml
KXED_TEST_DEPLOY_SCHEMA_CONTEXT=kind-kxed-schema tests/deploy/gateway-api-server-dry-run.sh
kind delete cluster --name kxed-schema
```

端到端控制器运行验证由 `cargo xtask k8s-runtime [gateway|ingress|all]`（已纳入 `cargo xtask release`）自动编排，分别建立独占 kind 集群安装固定版本 Envoy Gateway（`v1.9.0`）与 Traefik（chart `42.4.2`）：

| 验证维度 | 覆盖合同与断言 |
| --- | --- |
| 拓扑演进与切换 | 依次切换 `app`、`split` 与两阶段 `rollback`，经 `wait-app-endpoints.sh` 确认三类 EndpointSlice 收敛后再前台级联清理旧工作负载 |
| 全协议与鉴权互通 | `protocol-smoke` 验证匿名回 401、越权回 403，合法 JWT 跑通 HTTP、WS、TCP、UDP、Task 及 `public -> background -> public` 跨 Pod 事件回推 |
| 运维隔离与网络策略 | 经 `port-forward` 核对后台 Pod 私网指标增长且公网访问运维路径回 404；摘除入口命名空间 `kxed.io/http-ingress=true` 标签阻断流量，恢复后复通 |
| 连接限额与长连保持 | Traefik Ingress 路径实测单来源第 257 条 WebSocket 升级精确回 429，且空闲连接保持 200 秒不断线 |

## 3. 容器与 EC2 代理运行冒烟

构建本地 `kxed-full-backend:local` 镜像后，可直接在宿主机运行容器安全基线与反向代理冒烟：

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
