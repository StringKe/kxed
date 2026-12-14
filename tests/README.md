# 运行仓库测试

在仓库根目录按目标选命令。单个包的集成测试放在该包的 `tests/` 下。提交前的完整检查见[贡献指南](../CONTRIBUTING.md#本地门禁)。

| 要验证的行为 | 命令 | 通过条件 |
| --- | --- | --- |
| [默认启动与退出](runtime/README.md) | `cargo xtask default-process-smoke` | 两个示例在空环境下启动，请求结果正确，收到 SIGTERM 后正常退出 |
| [部署清单](deploy/README.md) | `tests/deploy/static.sh` | Compose、EC2 和 Kubernetes 配置符合静态约束 |
| [Kubernetes 控制器](deploy/README.md) | `cargo xtask k8s-runtime` | kind 集群中可以通过真实控制器访问服务 |
| [仓库规则](repo/README.md) | `cargo xtask code-shape` | 文件大小、注释和模块命名符合约定 |
| [发布包](repo/README.md) | `cargo xtask package` | 外部项目能从 `.crate` 归档编译运行 |

部署工具缺失时，按[静态检查说明](deploy/README.md)启用 Docker。结果为 `SKIP` 的检查没有运行，缺少证据时标记 `UNKNOWN`。

维护测试时，将 YAML 解析、Kustomize 约束和协议客户端写在 Rust `xtask` 中。Shell 负责调用 `kubectl`、Docker 和代理等外部进程。
