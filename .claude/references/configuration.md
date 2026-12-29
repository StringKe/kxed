# 配置变更从哪里查

用[配置参考](../../docs/reference/CONFIGURATION.md)核对完整键名、默认值、来源和错误。改动前查对应的 `ConfigSection` 与加载实现，改完按同一份配置分别验证预检和启动。

| 修改范围 | 要读的实现与手册 |
| --- | --- |
| 配置加载、环境选择与文件凭据 | [加载器](../../crates/core/src/config/loader.rs)、[来源与优先级](../../docs/reference/CONFIGURATION.md#来源与优先级)、[文件凭据](../../crates/core/src/config/secret_files.rs) |
| 配置段、类型与插件预检 | [插件扩展](../../crates/core/docs/PLUGIN.md)、[官方插件目录](../../crates/plugins/docs/README.md) |
| 监听、角色、独立端口与请求大小 | [角色与监听](../../docs/reference/CONFIGURATION.md#进程角色与监听)、[独立端口示例](../../docs/guide/32-jsonrpc-listener.md) |
| 任务数据源与故障恢复 | [存储协议](../../crates/runtime/docs/TASK-STORAGE.md)、[任务排空](../../docs/how-to/OPERATIONS.md#任务排空与恢复) |
| 多实例 bind、advertise、seeds 和部署预设 | [扩容](../../docs/how-to/SCALING.md)、[部署](../../deploy/README.md)及相应环境的说明 |
| 凭据、可信代理与预共享密钥 | [安全边界](../../SECURITY.md)、[加密配置](../../docs/reference/CONFIGURATION.md#加密配置文件) |

一个配置命名空间只由一份完整结构定义，避免新增平行的环境变量入口。相对配置目录的文件路径已经提供段名前缀。写示例时明确给出文件位置，核对文件、环境变量和程序读取的键一致。

验证来源优先级、非法值拒绝、报错脱敏与安全默认值。未认领顶层段和已认领段中的未知字段分别检查。带内部标签的枚举要显式保证未知字段被拒绝。默认值或校验范围变化时，同步配置参考、受影响部署示例和行为测试。
