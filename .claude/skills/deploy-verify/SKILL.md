---
name: deploy-verify
description: 验证 Docker image 与 compose、EC2、Kubernetes 部署拓扑的协议、退出行为和 manifest 自洽
---
在 `examples/full-backend/Dockerfile`、`deploy/**` 或 `tests/deploy/**` 变化后运行。所有拓扑使用同一个 full-backend 镜像。先读[部署入口](../../../deploy/README.md)和[测试说明](../../../tests/deploy/README.md)。分开记录静态检查、真实镜像与目标拓扑的结果。静态检查跳过了 Docker 项时，明确列出未验证项。

## 静态合同

```bash
cargo xtask compose-contract
cargo xtask ec2-env-contract
cargo xtask kustomize-contract <overlay>
deploy/compose/validate.sh
tests/deploy/static.sh
```

## 真实镜像

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
docker run --rm --interactive hadolint/hadolint:v2.15.1-alpine < examples/full-backend/Dockerfile
tests/deploy/container-smoke.sh
tests/deploy/ec2-proxy-smoke.sh
```

## Compose 拓扑

按受影响的拓扑选择 `n1`、`nginx`、`caddy`、`split` 或 `full-stack`。下面以 `n1` 为例。测试 `split` 时分别核对公开入口和后台的服务开关，避免通过容器名称推断实际的运行角色。

```bash
deploy/compose/smoke.sh n1
```

端口通过 `KXED_HTTP_PORT`、`KXED_TCP_PORT`、`KXED_UDP_PORT` 覆盖，默认 `18080`、`19443`、`19444`。

## Kubernetes

Gateway API schema 固定使用 v1.6.1 standard CRD。真实 runtime 与 server-side dry-run 在本机 OrbStack Docker 上自建临时 kind 集群：`cargo xtask k8s-rolling` 用 `kind-kxed-rolling`，`tests/deploy/gateway-api-server-dry-run.sh` 要求 `kind-kxed-schema`，结束后删除；不连接其他集群。部署目录不验收真实云账号、控制器、证书、网络策略或生产容量。

## 硬边界

- 公开入口不路由 `/metrics`。
- Fabric `7900/tcp` 与 `7901/udp` 不进入公网 load balancer，只存在于同一应用的可信私网。
- 生产 image 必须固定 registry `@sha256:` digest。
- 现有部署模板通过 `server.public.enabled`、`tasks.execution.enabled`、`tasks.scheduling.enabled` 与副本数分配同一二进制的职责。核对最终配置时，另查[角色与监听](../../../docs/reference/CONFIGURATION.md#进程角色与监听)中的默认值和冲突条件。
- `KXED__FABRIC__PLACEMENT__QUORUM` 与 seeds 配对：seeds 非空的 preset 必须 ≥ 2，EC2 单进程 env 不设置该键，k8s `rollback` 单副本设为 `1`；`ec2-env-contract` 与 `kustomize-contract` 校验这一配对。

## 完成条件

受影响拓扑的 smoke 与合同命令全部 `PASS`，未运行的标 `UNKNOWN` 并写明缺少的运行环境。
