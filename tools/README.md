# 仓库工具

在仓库根目录运行 `cargo xtask`。[Cargo 别名](../.cargo/config.toml)以 `--locked` 启动工具。客户端和模糊测试各有独立工作区，修改依赖后分别核对派生锁文件。

| 目标 | 从这里开始 | 接下来 |
| --- | --- | --- |
| 熟悉工具与环境 | `cargo xtask help`、`cargo xtask doctor` | 查看[子命令与依赖](xtask/README.md) |
| 核对本地 Git 钩子 | `cargo xtask hooks status` | 需要启用仓库钩子时执行 `cargo xtask hooks install` |
| 修改文档 | `cargo xtask docs-check --strict-prose` | 教程另跑 `cargo xtask guide-check`，见[写作规范](../docs/maintainers/WRITING.md) |
| 核对推送前检查 | [推送规则](../AGENTS.md) | [推送钩子](xtask/README.md#推送前快检)对纯文档执行严格文档检查，其余推送检查改动的 Rust 文件格式，并对直接改动的包运行 `cargo check --locked` |
| 检查真实服务 | `cargo xtask services rounds --affected HEAD --list` | 按[测试服务](../CONTRIBUTING.md#本地测试服务)准备对应后端 |
| 选择完整门禁或发布检查 | `cargo xtask gate --list`、`cargo xtask release --list` | 用 `--only` 单跑，失败修复后用 `--from` 续跑 |
| 检查独立工作区 | `cargo xtask clients check`、`cargo xtask fuzz check` | 见[客户端](../clients/README.md)与[回归样本](../fuzz/README.md) |

`--list` 只显示计划。`release` 执行发布前验证，实际上传包使用单独的 `publish` 命令。执行会重建临时集群或清理构建产物的命令前，先核对[影响范围](xtask/README.md#工作区和构建缓存)。

[命令手册](xtask/README.md) · [测试入口](../tests/README.md) · [贡献指南](../CONTRIBUTING.md)
