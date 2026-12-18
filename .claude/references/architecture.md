# 从需求找到实现

从[能力索引](../../docs/reference/CAPABILITIES.md)确定主包特性，再从[仓库布局](../../docs/maintainers/LAYOUT.md)查实现和导出的归属。核对产品边界时读[规格](../../docs/reference/SPEC.md)和[设计原理](../../docs/concepts/DESIGN.md)，同名术语按[术语表](../../docs/reference/GLOSSARY.md)区分。

| 改动范围 | 入口 | 容易漏掉的边界 |
| --- | --- | --- |
| 公开接口、路由与监听 | [Procedure](../../docs/reference/PROCEDURE.md)、[HTTP](../../docs/reference/HTTP.md)、[TCP 与 UDP](../../crates/kxed/src/protocol/README.md) | 主口和独立端口的路由、请求体上限、角色与关停顺序 |
| 集群内传输与跨应用调用 | [Fabric](../../crates/runtime/docs/FABRIC-TRANSPORT.md)、[Mesh](../../crates/plugins/docs/MESH.md) | 成员发现、连接授权、能否重放和何时确认业务完成 |
| Task、Cron 与事件 | [任务](../../crates/runtime/docs/TASK.md)、[任务存储](../../crates/runtime/docs/STORAGE.md)、[事件](../../crates/runtime/docs/EVENT.md) | 批量提交的部分接纳、暂停恢复、租约、持久化与重复执行 |
| 房间、连接与在线状态 | [Resident](../../crates/runtime/docs/RESIDENT.md)、[Presence](../../crates/runtime/docs/PRESENCE.md) | 接管后旧实例的写入、成员与连接的统计区别 |
| 新插件与存储 | [插件生命周期](../../crates/core/docs/PLUGIN.md)、[配置](configuration.md)、[插件目录](../../crates/plugins/docs/README.md) | 依赖顺序、预检、自定义存储和多节点共享 |
| 登录、授权、跨站与撤销 | [身份入口](../../crates/plugins/docs/AUTH-README.md)、[授权同步](../../crates/plugins/docs/AUTH-SYNC.md) | 会话、令牌、权限镜像和清单注册要分别核对 |
| 页面与客户端 | [Livecell](livecell.md)、[客户端](../../clients/README.md)、[设计资料](../../docs/design/README.md) | 渲染端、可信上下文、宿主责任和升级兼容性 |
| 部署与回退 | [部署](../../deploy/README.md)、[安全](../../SECURITY.md)、[恢复演练](../../docs/maintainers/RELIABILITY.md) | 停机时限、健康探针、旧数据与新旧版本互通 |
| 测试与容量 | [贡献指南](../../CONTRIBUTING.md)、[性能验收](../../benchmark/docs/BENCH.md)、[历史结果](../../docs/maintainers/PERFORMANCE.md) | 运行环境、测量版本和未覆盖条件 |

## 跨模块约束

- Fabric 先于插件启动，晚于全部插件关闭。它不参与插件依赖图。
- 数据源按应用配置选择。增加进程数不会自动把内存数据迁到共享后端。共享数据库和命名空间的实例共同领取持久任务。
- 接纳、持久化和业务完成分开判定。外部副作用由业务方保证幂等。
