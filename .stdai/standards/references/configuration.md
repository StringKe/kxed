---
type: references
name: configuration
description: ConfigLoader 优先级链、环境变量映射、关键默认值与 fail-closed 行为
applyTo:
  - "crates/core/**"
  - "deploy/**"
  - "**/config/**"
---

# 配置阅读入口

以下路径均相对于仓库根目录。来源、覆盖优先级、键名、默认值和错误语义以 `docs/CONFIGURATION.md` 为准。

| 修改范围 | 相关合同 |
| --- | --- |
| ConfigLoader、ConfigRepository、ConfigSection | `docs/CONFIGURATION.md`、`docs/PLUGIN.md` |
| Task 数据源与恢复参数 | `capabilities/task/STORAGE.md` |
| Plugin 特有配置 | 对应 `plugins/<name>/README.md` |
| 多实例 bind、advertise、seed 与 preset | `deploy/README.md` 和具体部署 README |
| secret、可信代理与 PSK | `SECURITY.md` |

一个 namespace 只有一个完整 schema owner，不建立平行环境变量入口。新增 typed 配置覆盖 source precedence、非法值、错误脱敏和 fail-closed。未认领的顶层 namespace 与已认领 section 内的 unknown field 是不同合同；带内部标签的枚举需要显式保证未知字段拒绝。

修改默认值或校验范围时，同时更新配置参考、受影响的部署示例和相关行为测试。此 reference 不复制配置表。
