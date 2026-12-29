# 客户端、调试条与页面设计

选接入方式时先查[客户端与宿主](../../clients/README.md)。要理解跨端调用如何选择执行位置，或页面如何关联调试数据，再读这里的设计说明。

| 要解决的问题 | 设计说明 | 使用手册和示例 |
| --- | --- | --- |
| 同一页面接入浏览器、服务端渲染和原生宿主 | [跨端调用、资源更新与回退](KXED-CLIENTS.md) | [Web SSR](../../crates/plugins/docs/WEB-SSR.md) · [Solid](../../clients/solid/README.md) · [更新分发](../../crates/plugins/docs/DELIVERY.md) |
| 把一次页面交互与服务端记录对应起来 | [调试会话、权限与页面注入](KXED-DEBUG.md) | [调试条配置和端点](../../crates/plugins/docs/DEBUG-BAR.md) · [排错](../guide/troubleshooting.md) |
| 后台导航条目显示待处理数量并实时提醒 | [菜单角标与新事项提醒](FLY-NAV-BADGES.md) | [Fly 菜单角标](../../crates/livecell/docs/FLY.md#菜单角标与提醒) · [完整后台示例](../../examples/full-admin/README.md) |
| 划分 Livecell 内部的前端与 Rust，整理前端目录和构建 | [前端分层与目录](FRONTEND-LAYERING.md) | [Livecell 组件](../../crates/livecell/docs/LIVECELL-COMPONENT.md) |
| 查设计变量、组件规格、页面搭配与交互规则 | [设计系统库](kxed-design-system.lib.pen) | [Fly 页面规范](../../crates/livecell/docs/FLY-DESIGN.md) · [完整后台示例](../../examples/full-admin/README.md) |

## 布局画板目录

[kxed-design-system.lib.pen](kxed-design-system.lib.pen) 是 kxed 的设计系统库，用支持 Pencil 格式的编辑器打开。文件有 19 页、140 个画板。页号的十位是分区：0 开始，1 基础，2 组件，3 模式，4 模板。

| 页面 | 画板数 | 对照内容 | 实现参考 |
| --- | ---: | --- | --- |
| 00 使用说明 | 8 | 库的用法、命名、变量分层、组件与代码对照、修改步骤、变更记录 | [设计系统](../../crates/livecell/docs/SDUI-DESIGN.md) |
| 10 颜色 | 4 | 色板、语义颜色与组件派生色 | [Token 分层](../../crates/livecell/docs/SDUI-DESIGN.md#token-分层) |
| 11 字体与图标 | 2 | 字号、行高、字重与图标尺寸 | [Token 分层](../../crates/livecell/docs/SDUI-DESIGN.md#token-分层) |
| 12 间距、尺寸与圆角 | 5 | 间距、圆角、控件高度、组件尺寸与断点 | [Token 分层](../../crates/livecell/docs/SDUI-DESIGN.md#token-分层) |
| 13 层级、阴影与动效 | 3 | 层级、浮层阴影与动效 | [Token 分层](../../crates/livecell/docs/SDUI-DESIGN.md#token-分层) |
| 20 操作 | 6 | 按钮、链接、关闭与汉堡按钮、快捷键与代码 | [组件索引](../../crates/livecell/docs/SDUI.md) |
| 21 表单 | 11 | 字段外壳、输入框、选择器、勾选与开关、上传与重复条目 | [表单](../../crates/livecell/docs/SDUI-FORMS.md) |
| 22 数据展示 | 15 | 表格、徽标、头像、卡片、详情、指标、图表、列表与树 | [表格](../../crates/livecell/docs/SDUI-TABLES.md) |
| 23 反馈 | 7 | 提示消息、加载、进度、空状态与结果页 | [布局组件](../../crates/livecell/docs/SDUI-LAYOUT.md) |
| 24 浮层 | 8 | 对话框、抽屉、气泡、菜单、下拉（含 Cascader 与 Autocomplete）、日期与时间面板 | [组件索引](../../crates/livecell/docs/SDUI.md) |
| 25 导航 | 7 | 侧栏、顶栏、页头、页签、步骤条与分页 | [导航](../../crates/livecell/docs/FLY-DESIGN.md#panel-与导航) |
| 26 布局与容器 | 4 | 分区、栅格、Tabs、折叠与分隔 | [布局组件](../../crates/livecell/docs/SDUI-LAYOUT.md) |
| 30 页面搭配 | 8 | 列表、筛选、表格行、表单、浮层、详情、设置与分页的组合 | [页面规范](../../crates/livecell/docs/FLY-DESIGN.md) |
| 31 交互规则 | 11 | 交互与版式规则的正反对照 | [页面规范](../../crates/livecell/docs/FLY-DESIGN.md) |
| 40 外壳与导航 | 8 | 导航模式、应用启动与切换、独立页面 | [页面规范](../../crates/livecell/docs/FLY-DESIGN.md#全局视觉) |
| 41 账户、登录与错误页 | 7 | 登录、两步验证、个人中心与错误页 | [账户与租户](../../crates/livecell/docs/FLY-DESIGN.md#账户租户与管理设置) |
| 42 业务页面 | 9 | 渠道管理示例、看板与复杂交互、员工管理列表 | [完整后台示例](../../examples/full-admin/README.md) |
| 43 移动端 | 7 | 390 像素宽度下的抽屉、列表、表单与账户页 | [整页验收](../../crates/livecell/docs/FLY-DESIGN.md#整页验收清单) |
| 44 主题与换肤 | 10 | 外壳变量、亮暗、主色与可换范围 | [配色与对比度](../../crates/livecell/docs/SDUI-DESIGN.md#配色与对比度) |

开发按下面的顺序查：

1. 在 10 到 13 页查变量。变量 `kxed-*` 对应 CSS 变量 `--kxed-*`，例外见使用说明。
2. 在 20 到 26 页按类别查组件的结构、状态与插槽。
3. 在 30、31 页查搭配和规则，在 40 到 44 页查整页。
4. 在 00 使用说明的对照表里，按组件名找 Rust 类型、样式文件和文档。

修改设计稿前先读 00 使用说明里的命名规则和修改步骤。

画板用于讨论信息层级和交互状态。颜色、间距、断点和默认组件行为以[现行设计系统](../../crates/livecell/docs/SDUI-DESIGN.md)及实际渲染为准。检查权限、提交失败、重新进入与键盘焦点时，要在运行中的页面操作。

后端执行模型、授权与 OAuth 的设计说明见[框架原理](../concepts/README.md)。
