# 运行仓库测试

在仓库根目录按改动选命令。这里放跨包测试、部署脚本和独立消费者。单包集成测试在各包的 `tests/` 目录，按包名、特性和测试目标运行。

| 要验证的行为 | 命令 | 通过条件 |
| --- | --- | --- |
| 纯文档推送 | `cargo xtask docs-check --strict-prose` | [钩子](../tools/xtask/README.md#推送前快检)判定所有更新只涉及文档，严格检查通过 |
| 其余推送（含 `main`） | [推送钩子](../tools/xtask/README.md#推送前快检)调用 `rustfmt` 和 `cargo check --locked` | 改动的 Rust 文件格式正确，直接改动的包及其必要依赖通过编译检查 |
| 文档与示例 | `cargo xtask docs-check --strict-prose`、`cargo xtask guide-check` | 链接、术语和篇幅符合要求。教程能还原为独立工程，验证块输出符合预期 |
| [默认启动与退出](runtime/README.md) | `cargo xtask default-process-smoke` | 两个示例响应正确并在 SIGTERM 后正常退出，`fly-tenant` 离线预检能识别缺失配置 |
| [部署清单](deploy/README.md) | `cargo xtask compose-contract`、`tests/deploy/static.sh` | 分别核对 Compose 拓扑和部署脚本、EC2、Kubernetes 等静态约束 |
| [Kubernetes 控制器](deploy/README.md) | `cargo xtask k8s-runtime` | kind 集群中可以通过真实控制器访问服务 |
| [仓库规则](repo/README.md) | `cargo xtask code-shape` | 文件大小、注释和模块命名符合约定 |
| [发布包](repo/README.md) | `cargo xtask package` | 外部项目能从 `.crate` 归档编译运行 |
| [已有输入回归](../fuzz/README.md) | `cargo xtask fuzz replay` | 回放仓库收录的回归样本 |

## 选择定向测试

以下三条命令分别检查独立 JSON-RPC 监听的端口与请求体隔离、Presence 订阅和成员计数、持久事件按业务键重发。运行后查看通过数、跳过数和失败用例。若显示 `0 tests`，先核对测试特性与过滤条件。

```bash
cargo test --locked -p kxed --features rpc-jsonrpc --test dedicated_jsonrpc_listener
cargo test --locked -p kxed --test integration presence_queries
cargo test --locked -p kxed --test durable_event keyed_delivery
```

真实库用例还需要[本地测试服务](../CONTRIBUTING.md#本地测试服务)。用 `cargo xtask services rounds --affected HEAD --list` 核对当前改动涉及的轮次，再按后端运行。部署工具缺失时按[静态检查说明](deploy/README.md)启用 Docker。

记录验证结果时写清运行的命令、版本、环境和判断依据。实际通过或失败分别记 `PASS`、`FAIL`。不适用的步骤记 `SKIP`，缺少运行证据的结论记 `UNKNOWN`。

维护测试时，将 YAML 解析、Kustomize 约束和协议客户端写在 Rust `xtask` 中。Shell 负责调用 `kubectl`、Docker 和代理等外部进程。
