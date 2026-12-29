# 修改页面前先查哪一层

分层约束见[应用边界](../rules/livecell-boundary.md)。先确定改动发生在组件、表格、资源页、传输还是浏览器运行时，再选对应的入口。

| 范围 | 阅读入口 |
| --- | --- |
| 生命周期、事件、协议、局部更新与页面重挂 | [Livecell](../../crates/livecell/docs/LIVECELL.md) |
| Schema、布局、展示和图表 | [SDUI](../../crates/livecell/docs/SDUI.md)、[布局](../../crates/livecell/docs/SDUI-LAYOUT.md)、[展示](../../crates/livecell/docs/SDUI-DISPLAY.md)、[图表](../../crates/livecell/docs/SDUI-CHARTS.md) |
| 字段、校验、联动与上传 | [字段](../../crates/livecell/docs/SDUI-FIELDS.md)、[表单](../../crates/livecell/docs/SDUI-FORMS.md)、[上传上下文](../../crates/livecell/docs/LIVECELL.md#读取上传上下文) |
| 行动作、排序、筛选、分页与选中项 | [表格](../../crates/livecell/docs/SDUI-TABLES.md) |
| 资源、权限、关联、记录存储 | [Fly](../../crates/livecell/docs/FLY.md)、[限制表单写入](../../docs/guide/34-fly-records.md) |
| 面板、仪表盘和后台设计 | [Fly 设计](../../crates/livecell/docs/FLY-DESIGN.md)、[设计资料](../../docs/design/README.md) |
| Agent 后台开发技能与页面选型 | [Fly 开发技能](../skills/kxed-fly-development/SKILL.md)（同版 CLI：`ai docs show`、`ai page plan`） |
| 完整 CRUD 与自定义组件 | [后台实作](../../crates/livecell/docs/FLY-GUIDE.md)、[组件实作](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| Host SPI、HTTP、WebSocket 与跨节点转发 | [Livecell 插件](../../crates/plugins/docs/LIVECELL-HOST.md)和[配置](../../docs/reference/CONFIGURATION.md) |
| 浏览器构建和第三方资源 | [包说明](../../crates/livecell/README.md)、[资源校验](../../crates/livecell/assets/vendor/README.md) |

## 需要分别验证的行为

- 标准、简单和游标分页都要核对排序与过滤。游标只定位记录，查询条件变化后旧选择失效。执行批量动作前重新核对租户、可见性和权限。
- 页面重挂时重新授权。拒权后检查旧内容能否继续访问。业务副作用由服务层按幂等键保护。
- 跨节点上传时，接入节点可能找不到页面。分别测试完整上下文和空上下文，写入前检查实际操作者与权限。
