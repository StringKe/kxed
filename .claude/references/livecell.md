# Livecell 阅读入口

路径均相对于仓库根目录；分层与约束另见 `.claude/rules/livecell-boundary.md`。

| 修改范围 | 主文档 |
| --- | --- |
| 生命周期、原生事件、wire、morph、恢复 | `crates/livecell/docs/LIVECELL.md` |
| Schema、字段、分页、动作、布局 | `crates/livecell/docs/SDUI.md` |
| Resource、CRUD、权限、关联与 SeaORM | `crates/livecell/docs/FLY.md` |
| Panel、Dashboard、Manager、Admin 设计 | `crates/livecell/docs/FLY-DESIGN.md` |
| 完整 CRUD 教程 | `crates/livecell/docs/FLY-GUIDE.md` |
| 字段、列、Entry、Widget 与浏览器扩展 | `crates/livecell/docs/LIVECELL-COMPONENT.md` |
| Host SPI、HTTP/WebSocket 与 mesh | `crates/plugins/docs/LIVECELL.md` |
| Browser 构建与 vendor | `crates/livecell/README.md`、`crates/livecell/assets/vendor/README.md` |
| typed 配置 | `docs/reference/CONFIGURATION.md` |

## 补充约束

- 标准分页与游标分页共享 TableQuery，游标不是权限凭证；新查询使旧选择失效。
- 页面恢复不提供全局唯一副作用，重挂须重新授权，业务幂等由 service 保证。
