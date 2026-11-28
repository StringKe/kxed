# tests

本目录存放跨 crate 的仓库级集成、运行时与部署验证套件；单 crate 自身的单元测试与集成测试保留在各自包内的 `tests/` 目录。完整门禁执行顺序见 [贡献指南](../CONTRIBUTING.md)。

| 子目录 | 验证范围 | 主要运行入口 |
| --- | --- | --- |
| [runtime](runtime/README.md) | 空环境变量启动真实 `examples/full-backend` 与 `examples/hello` 进程，验证框架零配置默认值与优雅退出 | `cargo xtask default-process-smoke` |
| [deploy](deploy/README.md) | Compose、EC2、Kubernetes 清单静态不变量，以及真实容器、反向代理与 kind 控制器冒烟 | `tests/deploy/static.sh`、`cargo xtask k8s-runtime` |
| [repo](repo/README.md) | 全仓代码形状规则，以及从实际 `.crate` 归档编译运行的外部消费者契约夹具 | `cargo xtask code-shape`、`cargo xtask package` |

## 执行与裁决约定

- 实现边界：YAML 解析、Kustomize 契约与全协议测试客户端均由 Rust `xtask` 实现；Shell 脚本只编排 `kubectl`、Docker 与代理等外部进程。
- 工具缺失与容器兜底：设置 `KXED_DEPLOY_DOCKER=1` 后，本机缺失的 NGINX、`promtool`、`kubeconform`、Caddy 与 `systemd-analyze` 自动在固定镜像容器中运行；外部工具不可用导致的 `SKIP` 不代表验证通过，缺失的运行证据一律记 `UNKNOWN`。
