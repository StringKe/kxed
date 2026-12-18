# 选择仓库工具

先按[贡献指南](../../CONTRIBUTING.md)选检查范围。命令以 [xtask 手册](../../tools/xtask/README.md)和[实际入口](../../tools/xtask/src/main.rs)为准。改动完成后按[证据要求](../../CONTRIBUTING.md#pull-request-证据)记录结果。

| 场景 | 看哪里 |
| --- | --- |
| 文档、示例和首页工程 | [写作与验证](../../docs/maintainers/WRITING.md)、[示例](../../examples/README.md)、[仓库外消费者](../../CONTRIBUTING.md#readme-consumer) |
| 测试归属、工作区和存储 | [测试目录](../../tests/README.md)、[仓库测试](../../tests/repo/README.md)、[本地服务](../../CONTRIBUTING.md#本地测试服务) |
| 提交和推送时的检查范围 | [Git 钩子规则](../../AGENTS.md)、[推送前快检](../../tools/xtask/README.md#推送前快检) |
| 开发验证和发版前的完整门禁 | [贡献指南](../../CONTRIBUTING.md#本地门禁)、[验证规则](../rules/verification-gates.md) |
| 浏览器和原生宿主 | [Livecell 构建](../../crates/livecell/README.md)、[客户端与独立锁文件](../../clients/README.md)、[前端包](../../docs/how-to/NPM-PACKAGES.md) |
| 性能对照与故障恢复 | [基准命令](../../benchmark/README.md)、[验收阈值](../../benchmark/docs/BENCH.md)、[故障测试](../../docs/maintainers/RELIABILITY.md) |
| Compose、EC2、Kubernetes 和镜像 | [部署目录](../../deploy/README.md)、[部署测试](../../tests/deploy/README.md) |
| 依赖与发布 | [安全](../../SECURITY.md)、[上游补丁](../../third_party/README.md)、[发布流程](../../docs/maintainers/RELEASING.md) |

## 工具链与缓存

- Cargo 命令使用 `--locked`。[别名](../../.cargo/config.toml)已经为 `cargo xtask` 加入该选项。工具链版本由 [rust-toolchain.toml](../../rust-toolchain.toml)指定。mise 用户执行 `mise settings add idiomatic_version_file_enable_tools rust`。
- [xtask 的工具链处理](../../tools/xtask/src/support/toolchain.rs)在能定位工具链时，把对应的 `bin` 放到派生的 Cargo、rustc 和 rustfmt 进程的 `PATH` 前面。对 Cargo 还会在找到编译器时设置子进程的 `RUSTC`。这不会改动父终端的环境。
- 默认特性和全特性复用根 `target/`。独立客户端和 fuzz 的锁文件分别由各自的命令维护。缓存清理按[贡献指南](../../CONTRIBUTING.md)执行。
- 零配置冒烟会启动真实进程。默认端口冲突时先检查归属，保留用户的服务。验证流程负责清理它创建的数据库、容器、浏览器和临时目录。
