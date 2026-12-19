# 客户端、调试条与页面设计

选接入方式时先查[客户端与宿主](../../clients/README.md)。要理解跨端调用如何选择执行位置，或页面如何关联调试数据，再读这里的设计说明。

| 要解决的问题 | 设计说明 | 使用手册和示例 |
| --- | --- | --- |
| 同一页面接入浏览器、服务端渲染和原生宿主 | [跨端调用、资源更新与回退](KXED-CLIENTS.md) | [Web SSR](../../crates/plugins/docs/WEB-SSR.md) · [Solid](../../clients/solid/README.md) · [更新分发](../../crates/plugins/docs/DELIVERY.md) |
| 把一次页面交互与服务端记录对应起来 | [调试会话、权限与页面注入](KXED-DEBUG.md) | [调试条配置和端点](../../crates/plugins/docs/DEBUG-BAR.md) · [排错](../guide/troubleshooting.md) |
| 后台导航条目显示待处理数量并实时提醒 | [菜单角标与新事项提醒](FLY-NAV-BADGES.md) | [Fly 菜单角标](../../crates/livecell/docs/FLY.md#菜单角标与提醒) · [完整后台示例](../../examples/full-admin/README.md) |
| 选择后台外壳、表单和移动端布局 | [布局源文件](kxed-layouts.pen) | [Fly 页面规范](../../crates/livecell/docs/FLY-DESIGN.md) · [完整后台示例](../../examples/full-admin/README.md) |

## 布局画板目录

用支持 Pencil 格式的编辑器打开 [kxed-layouts.pen](kxed-layouts.pen)。文件有 5 页、34 个画板。先在总览选外壳，再到对应页面比较展开、折叠、窄屏和暗色状态。

| 页面 | 画板数 | 对照内容 | 实现参考 |
| --- | ---: | --- | --- |
| 01 · 布局总览与主题对照 | 12 | 启动器、后台、个人中心、登录和独立站点 | [页面规范](../../crates/livecell/docs/FLY-DESIGN.md#全局视觉) |
| 02 · PanelLayout 导航与应用切换 | 5 | 侧栏、顶栏、混合导航与切换器 | [导航](../../crates/livecell/docs/FLY-DESIGN.md#panel-与导航) |
| 03 · AppLayout 账户、AuthLayout 登录与错误页 | 6 | 资料、设备、通行密钥、令牌、双因素验证与错误页 | [账户与租户](../../crates/livecell/docs/FLY-DESIGN.md#账户租户与管理设置) |
| 04 · 看板、表格、详情与表单 | 4 | 指标、批量操作、详情、选择器与浮层 | [表格](../../crates/livecell/docs/SDUI-TABLES.md) · [表单](../../crates/livecell/docs/SDUI-FORMS.md) |
| 05 · 移动端布局与暗色主题 | 7 | 390 像素宽度下的抽屉、卡片、表单、登录与验证 | [布局组件](../../crates/livecell/docs/SDUI-LAYOUT.md) · [整页验收](../../crates/livecell/docs/FLY-DESIGN.md#整页验收清单) |

画板用于讨论信息层级和交互状态。颜色、间距、断点和默认组件行为以[现行设计系统](../../crates/livecell/docs/SDUI.md#设计系统)及实际渲染为准。检查权限、提交失败、重新进入与键盘焦点时，要在运行中的页面操作。

后端执行模型、授权与 OAuth 的设计说明见[框架原理](../concepts/README.md)。
