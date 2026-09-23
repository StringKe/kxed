---
type: references
name: livecell
description: Livecell、SDUI 与 Fly 的合同入口、层级所有权和验证范围
applyTo:
  - "plugins/livecell/**"
  - "examples/livecell-foundation/**"
  - "examples/livecell-cluster/**"
---

# Livecell 阅读入口

以下路径均相对于仓库根目录。三层分别是 `kxed-livecell` runtime、`kxed-livecell-sdui` 基础组件与独立 `kxed-livecell-fly` 应用层。`kxed-plugin-livecell` 负责 host 接线。

| 修改范围 | 主文档 |
| --- | --- |
| 生命周期、原生事件、wire、morph、恢复 | `docs/LIVECELL.md` |
| Schema、字段、标准与游标分页、动作、布局 | `docs/SDUI.md` |
| Resource、CRUD、权限、关联与 SeaORM | `docs/FLY.md` |
| Panel、Dashboard、Manager、Admin 的视觉与交互 | `docs/FLY-DESIGN.md` |
| 完整 CRUD 教程 | `docs/FLY-GUIDE.md` |
| 字段、列、Entry、Widget 和浏览器扩展 | `docs/LIVECELL-COMPONENT.md` |
| Host SPI、HTTP/WebSocket 与 mesh | `plugins/livecell/plugin/README.md` |
| Browser 构建与 vendor | `plugins/livecell/engine/README.md`、各层 `assets/vendor/README.md` |
| typed 配置 | `docs/CONFIGURATION.md` |

## 实现约束

- render 同步，异步数据和授权在 mount 或 event 中完成。组件树不直接执行 SQL。
- SDUI 不持有 Resource service；Fly 不复制字段、表格、FormState 或 CSS。
- 身份取可信 Viewer。service 在查询、总数、写入中保持租户与行级条件，动作可见性不能代替授权。
- 标准分页与游标分页共享 TableQuery，游标不是权限凭证。新查询使旧选择失效。
- Runtime 统一处理原生事件、字段更新、IME、debounce、throttle 和离页取消。
- 页面恢复不提供全局唯一副作用。重挂重新授权，业务幂等由 service 保证。
- N>1 缺少 host mesh 注入时启动失败；上传存储与本地资产覆盖必须全集群可读或一致。
- 样式使用普通 CSS 与语义 class，不引入 Tailwind、utility CSS framework 或 PostCSS。

验证采用公开组件行为、真实浏览器、外部 package consumer 和集群进程。命令顺序见 `CONTRIBUTING.md`；这份 reference 不记录测试计数或某次运行结果。
