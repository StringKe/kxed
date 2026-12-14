# 仓库工具

所有命令都在仓库根目录运行，使用工作区的 Rust 工具链和 `Cargo.lock`。

| 目标 | 命令 |
| --- | --- |
| 查看可用操作 | `cargo xtask help` |
| 检查环境 | `cargo xtask doctor` |
| 查看日常检查顺序 | `cargo xtask gate --list` |
| 查看发布检查顺序 | `cargo xtask release --list` |

[命令手册](xtask/README.md) · [测试入口](../tests/README.md) · [贡献指南](../CONTRIBUTING.md)
