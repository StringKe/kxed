# kxed-cli-ops

应用通过 [`service` 命令](../../docs/guide/04-commands.md#内建命令)管理 Linux systemd 服务或 macOS LaunchAgent。需要把模板嵌入自己的部署工具时，可以直接用本包生成服务定义。

## 预览服务定义

在应用二进制所在目录执行下列只读命令。`show` 输出目标格式的单元或 plist。`add --dry-run` 显示将修改的文件和将执行的命令，既不写服务文件，也不调用服务管理器。

```bash
./app service show --name orders --format systemd
./app service show --name orders --format launchd
./app service add --name orders --user --dry-run
```

`--name` 默认取二进制文件名，`--workdir` 默认取当前目录。服务读相对路径时，先确认工作目录中有配置文件。Linux 系统服务可用 `--memory-max` 和 `--privileged-ports`。`--user` 选择 Linux 用户服务或 macOS LaunchAgent。查状态、更新和删除时保持服务名与作用域一致。

`service show/add/update --env-file` 指定给服务使用的环境文件。systemd 生成 `EnvironmentFile=`，launchd 将内容写入 `EnvironmentVariables`，因此预览 plist 也可能包含值。不要把带真实值的预览贴进日志。应用命令读取配置时的 `--env-file` 另见[配置来源与优先级](../../docs/reference/CONFIGURATION.md#来源与优先级)。

| 操作 | 行为 |
| --- | --- |
| `service add`、`service update` | 前者注册并启动，现有文件内容不同需显式 `--force`。后者更新已登记的定义并重启。两者可用 `--dry-run` 预览 |
| `service status`、`start`、`stop`、`restart` | 查询状态或控制当前进程。更换二进制或配置后，用 `restart` 并核对状态和就绪探针 |
| `service enable`、`service disable` | 同时控制当前运行状态与开机或登录后的自动启动 |
| `service remove` | 停止并移除服务定义，保留工作目录。支持 `--dry-run` |

## 生成 systemd 模板

| 模块 | 用途 |
| --- | --- |
| `unit` | 校验服务名和路径，生成 systemd 单元 |
| `systemd` | 用 `systemctl` 管理 Linux 系统服务或用户服务 |
| `launchd` | 生成 macOS LaunchAgent 配置并调用 `launchctl` |

`unit::ServiceUnit::render` 按基本字段输出。需要多实例模板时，先构建 `ServiceUnitExtras`，再把它传给 `unit.render_with_extras(&extras)`。空扩展与 `render()` 的输出相同。

<!-- 不编译：本包未将 README 纳入 doctest，完整模板用例见 src/unit/mod.rs -->
```rust,ignore
use kxed_cli_ops::unit::{is_plain_template_path, ServiceUnitExtras};

let env = "-/etc/orders/%i.env";
assert!(is_plain_template_path(env));
let mut extras = ServiceUnitExtras::new();
extras
    .wants("redis.service")
    .after("redis.service")
    .condition_path_exists("/srv/orders/%i/current")
    .extra_environment_file(env)
    .syslog_identifier("orders-%i");
```

| 扩展项 | 入口和默认行为 |
| --- | --- |
| 依赖与条件 | `wants`、`after` 追加到默认的 `network-online.target`，`condition_path_exists` 可重复调用 |
| 环境和凭据 | `environment` 增加变量，`extra_environment_file` 在主文件后追加文件，`load_credential_encrypted` 接收凭据名和路径 |
| 启动与恢复 | `exec_start_override` 替换启动命令。默认 `Restart=on-failure`，[配置预检失败](../../docs/reference/CONFIGURATION.md#配置预检)会阻止重启。可用 `restart_policy` 和 `start_limit_interval_sec` 调整策略 |
| 存活与停机 | `watchdog_sec` 和 `timeout_stop_sec` 默认均为 30 秒。`watchdog_sec(None)` 省略看门狗配置。设置停机时长前先核对[排空预算](../../docs/reference/LIMITS.md#2-生命周期预算) |
| 限额与日志 | `limit_nofile` 用于系统服务，`limit_core` 配置 core 文件限额，`standard_output`、`standard_error`、`syslog_identifier` 指定日志位置和标识 |

自行渲染时先校验输入。`is_plain_name` 拒绝路径分隔符、`.` 和 `..`，`is_plain_path` 不接受空白和变量展开，`is_plain_template_path` 另允许 `%i` 和可选环境文件的前导 `-`。渲染器会直接写入命令和变量，只使用可信配置。详见[模板实现与测试](src/unit/mod.rs)。

Linux 实例的安装与验证见 [EC2 部署](../../deploy/ec2/README.md)。

[源码仓库](https://github.com/StringKe/kxed) · [kxed 主包](https://crates.io/crates/kxed)
