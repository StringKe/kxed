# kxed-cli-ops

`kxed-cli-ops` 是 `kxed` 框架的独立运维安装与操作系统服务后端 crate，承载：

- `unit`：systemd service 单元模板渲染与名称/路径校验
- `systemd`：Linux 系统级与用户级 `systemctl` 安装、启停与卸载后端
- `launchd`：macOS LaunchAgent XML plist 渲染与 `launchctl` 后端

将其从 `kxed` 宿主中剥离，让 `kxed` 的内置 CLI 保持薄调度入口，不与操作系统服务后端实现耦合。

- 官网与文档：<https://kxed.dev>
- 源代码仓库：<https://github.com/StringKe/kxed>
- 顶层 Facade 包：<https://crates.io/crates/kxed>
