---
type: references
name: architecture
description: kxed 分层、Fabric 位置、plugin lifecycle、进程能力开关、协议表面与 Task 语义
applyTo:
  - "crates/**"
  - "capabilities/**"
  - "plugins/**"
  - "examples/**"
---

# 架构阅读入口

以下路径均相对于仓库根目录。产品文档的职责和总索引见 `docs/README.md`。

| 修改范围 | 先读 |
| --- | --- |
| 产品目标与能力选择 | `docs/MODEL.md`、`docs/SPEC.md` |
| 术语含义 | `docs/GLOSSARY.md` |
| 所有权与依赖方向 | `docs/LAYOUT.md` |
| 内部机制与设计约束 | `docs/DESIGN.md` |
| Fabric、背压与 wire | `docs/FABRIC-TRANSPORT.md`、`docs/BENCH.md` |
| Task、Cron 与 MapReduce | `capabilities/task/STORAGE.md`、`docs/SPEC.md` |
| Resident 放置与故障恢复 | `docs/RESIDENT.md` |
| Plugin 与配置扩展 | `docs/PLUGIN.md`、`docs/CONFIGURATION.md` |
| token、session 与账户撤销 | `docs/AUTH.md`、`docs/FLY.md` |
| Livecell、SDUI、Fly | `docs/LIVECELL.md`、`docs/SDUI.md`、`docs/FLY.md` |
| 部署与运维 | `deploy/README.md`、`SECURITY.md` |
| 验证方法与结果 | `CONTRIBUTING.md`、`docs/BENCH.md`、`docs/verification/README.md` |

## 实现约束

- N=1 与 N>1 使用相同 handler、业务类型和 API。节点身份、成员与路由留在内部 Fabric。
- Fabric 先于 Plugin 启动，晚于全部 Plugin 关闭。它不进入 Plugin 依赖图。
- capability 拥有语义，facade 只做默认 assembly 与 re-export。Task 的 Fabric adapter 由 host 反向注入。
- 数据源由应用配置，不根据进程数量切换。共享数据库与 namespace 的实例自动分担持久 Task 工作。
- admission 成功与业务完成分别判断。持久执行不替代业务副作用的幂等。
- 容量、失败与关闭行为从公开 API 或真实进程验证，静态阅读不能记为 PASS。

本 reference 只提供阅读入口和跨模块约束。API、默认值、协议和运行结果由表中的主文档维护，避免复制后产生冲突。
