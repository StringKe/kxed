# tests

跨 crate 的仓库级验证。单个 crate 自己的单元测试与集成测试留在各自的 `tests/` 目录，不放这里。

- [runtime](runtime/README.md)：启动真实的 `examples/full-backend` 与 `examples/hello` 进程，以空环境验证框架默认值和退出。
- [deploy](deploy/README.md)：静态模型、真实镜像、代理与 Kubernetes 验证。各命令声明所需环境。
- [repo](repo/README.md)：`code-shape` 规则入口，以及从实际 `.crate` archive 编译运行的 facade、Plugin、Fly 与 Task 存储 fixture consumer。

YAML 解析、Kustomize 合同与全协议 client 由 Rust `xtask` 提供。Shell 只编排 kubectl、Docker、proxy 这类外部进程，不调用仓库内的 Python 或 Ruby 驱动。

外部工具不可用时，脚本可能输出 `SKIP`；这不证明对应产品行为，缺少的运行证据仍记 `UNKNOWN`。设置 `KXED_DEPLOY_DOCKER=1` 后，NGINX 与本机缺少的 promtool、kubeconform、Caddy、`systemd-analyze` 校验在容器中执行。完整命令顺序见 [贡献指南](../CONTRIBUTING.md)，历史结果见 [验收记录](../docs/verification/README.md)。
