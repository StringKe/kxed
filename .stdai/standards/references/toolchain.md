---
type: references
name: toolchain
description: 构建、门禁、测试、示例与工具链的维护入口
---

# 工具链阅读入口

以下路径均相对于仓库根目录。命令由其使用文档维护，执行前读取对应入口，不从历史输出复制。

| 任务 | 入口 |
| --- | --- |
| 完整门禁、局部诊断、构建缓存 | `CONTRIBUTING.md` |
| Rust 自动化子命令 | `tools/xtask/README.md`、`tools/xtask/src/main.rs` |
| 测试归属与独立 consumer | `tests/README.md`、`tests/repo/README.md` |
| 示例运行 | `examples/README.md` 与具体示例 README |
| Browser 检查、测试与 bundle | `plugins/livecell/engine/README.md` |
| Release 性能与多进程测量 | `benchmark/README.md`、`docs/BENCH.md` |
| Compose、EC2、Kubernetes 与 image | `deploy/README.md`、`tests/deploy/README.md` |
| 依赖与安全检查 | `SECURITY.md` |

所有 Cargo 命令使用 `--locked`。`cargo xtask` 的 alias 由 `.cargo/config.toml` 定义，Rust toolchain 只由 `rust-toolchain.toml` 定义，xtask 不改写 `PATH` 与 `RUSTUP_TOOLCHAIN`；mise 用户执行 `mise settings add idiomatic_version_file_enable_tools rust`。default 与 all-features 构建共用默认 `target/`，清理规则见 `CONTRIBUTING.md`。

零配置进程 smoke 会启动真实应用并绑定默认端口。端口占用时先确认进程归属，不终止用户已有服务。独立数据库、容器、浏览器和临时目录由创建它的验证流程负责清理。
