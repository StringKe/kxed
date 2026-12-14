# kxed-cli-ops

应用通过 [service 命令](../../docs/guide/04-commands.md#内建命令)管理系统服务。此包生成服务定义，并调用操作系统提供的管理工具。

| 模块 | 用途 |
| --- | --- |
| `unit` | 校验服务名和路径，生成 systemd 单元 |
| `systemd` | 用 `systemctl` 管理 Linux 系统服务或用户服务 |
| `launchd` | 生成 macOS LaunchAgent 配置并调用 `launchctl` |

Linux 实例的安装与验证见 [EC2 部署](../../deploy/ec2/README.md)。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
