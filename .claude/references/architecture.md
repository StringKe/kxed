# 架构阅读入口

路径均相对于仓库根目录；文档总索引见 `docs/README.md`。

| 修改范围 | 先读 |
| --- | --- |
| 产品目标与能力选择 | `docs/concepts/README.md`、`docs/reference/SPEC.md` |
| 术语含义 | `docs/reference/GLOSSARY.md` |
| 所有权与依赖方向 | `docs/maintainers/LAYOUT.md` |
| 内部机制与设计约束 | `docs/concepts/DESIGN.md` |
| Fabric、背压与 wire | `crates/runtime/docs/FABRIC-TRANSPORT.md`、`benchmark/docs/BENCH.md` |
| Task、Cron 与 MapReduce | `crates/runtime/docs/STORAGE.md`、`docs/reference/SPEC.md` |
| Resident 放置与故障恢复 | `crates/runtime/docs/RESIDENT.md` |
| Plugin 与配置扩展 | `crates/core/docs/PLUGIN.md`、`docs/reference/CONFIGURATION.md` |
| token、session 与账户撤销 | `crates/plugins/docs/AUTH.md`、`crates/livecell/docs/FLY.md` |
| Livecell、SDUI、Fly | `crates/livecell/docs/LIVECELL.md`、`crates/livecell/docs/SDUI.md`、`crates/livecell/docs/FLY.md` |
| 部署与运维 | `deploy/README.md`、`SECURITY.md` |
| 验证方法与阈值 | `CONTRIBUTING.md`、`benchmark/docs/BENCH.md`、`docs/maintainers/PERFORMANCE.md` |

## 跨模块约束

- Fabric 先于 Plugin 启动、晚于全部 Plugin 关闭，不进入 Plugin 依赖图。
- 数据源由应用配置决定，不随进程数自动切换；共享数据库与 namespace 的实例自动分担持久 Task。
- admission 成功与业务完成分开判定，持久执行不替代业务副作用幂等。
