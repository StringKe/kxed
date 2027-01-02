---
name: kxed-fly-development
description: 写、改或审阅 kxed 后台界面（admin、Fly、SDUI、livecell）时先读：资源页 resource CRUD、列表 list、表格 table、单元格 cell、链接 link、按钮 button、页签 tabs、布局与窄屏 layout responsive、详情 detail、表单 form、仪表盘 dashboard、统计卡 stat card、图表 chart、弹窗 modal drawer、动作与批量 action bulk、筛选 filter、提示条 alert、空状态 empty、徽标 badge、复制 copy、金额 money、时间 datetime、上传预览 upload preview、分步 wizard、时间线 timeline、自定义页面与整页前端 frontend iframe、账户与登录页 account login，以及打算在 html_with 或 view! 里手写标签、类名、CSS 之前。
---

动手前先查 [意图对照表](../../../docs/reference/INTENT-INDEX.md)。

## 先读文件

本 skill、手册和示例在同一个 kxed 检出里，版本一致。下游仓库按自己锁定的版本读：

1. `Cargo.lock` 里 kxed 的 `source` 行，`#` 后面是提交号。
2. 检出目录是 `~/.cargo/git/checkouts/kxed-*/<提交号前 7 位>/`。
3. 在检出的 `crates/livecell/docs/` 和 `examples/` 里用业务词搜（如「整行可点」「统计卡」）。搜源码只用来确认签名。

下游任务不以远端主分支或本机的 kxed 开发检出为依据，也不访问已退役的 `kxed.dev`。应用二进制已编译且允许运行时，可用命令补充查询：

```bash
cargo run -- ai docs show
cargo run -- ai describe --json
cargo run -- ai page plan --kind resource --goal "运营在订单页核对状态并执行退款"
```

修订号为 `unknown` 或 `-dirty` 时，以当前锁定的本地检出源码与测试为准。

## 按情况读哪个文件

| 情况 | 读 |
| --- | --- |
| 有一个具体需求（单元格、卡片、弹窗、图表、布局、整页） | [需求对照表](components.md) |
| 要写 `html_with`、`view!` 或 CSS；组件像是缺能力；卡片宽度不对或窄屏溢出 | [陷阱与缺口](pitfalls.md) |
| 多区块页面、表单联动、详情字段、关联多表、动作确认、交付验收 | [页面计划与六课](lessons.md) |

起步写法见 [Fly 页面配方](../../../crates/livecell/docs/FLY-DESIGN.md#页面配方)。完整接口见[界面参考](../../references/livecell.md)、[Fly 手册](../../../crates/livecell/docs/FLY.md)与[表单手册](../../../crates/livecell/docs/SDUI-FORMS.md)。

键盘、读屏与应用要补的名称见[无障碍手册](../../../crates/livecell/docs/SDUI-ACCESSIBILITY.md)。

## 硬规则

- 自定义渲染闭包（`TextColumn::html_with`、`TableWidgetColumn::format_html`、`view!`）里渲染组件。
- 不手写 `<table>`、`<button>`、`<a>`、`<input>`、带样式的 `<div>` 与 `<span>`，不用 `format!` 拼 HTML 字符串。
- 不写 `kxed-` 开头的类名，不在应用 CSS 里覆盖 `kxed-` 选择器，不写内联 `style`。
- 没有对应组件时，按[缺口写法](pitfalls.md#确实没有时)处理，并回馈给 kxed。

## 最常见的需求

| 需求 | 用 |
| --- | --- |
| 单元格两行：名称加一行灰色说明 | `TextColumn::description_below`；名称指向别处时加 `TextColumn::url` |
| 可复制的短文本：ID、域名、密钥前缀 | 单元格用 `TextColumn::copyable`，别处用 `sdui::Code` 的行内形态加 `sdui::CopyButton` |
| 概览里的几行小表 | 仪表盘卡片用 `fly::TableWidget`，其余位置用 `Table::static_rows` |
| 统计卡、KPI | `sdui::StatWidget` 装一组 `sdui::Stat` |
| 提示条、警告、错误说明 | `sdui::Alert` |
| 金额 | `sdui::MoneyColumn`、`sdui::MoneyEntry`、`sdui::MoneyValue`、`sdui::MultiMoneyColumn`、`sdui::MultiMoneyEntry`，支持 `Currency::register_decimals` 按币种声明或 `.scale(n)` 逐列/逐项指定小数位 |
| 时间 | `sdui::DateColumn`、`sdui::DateEntry`，加 `viewer_time_zone` |
| 整页前端：编辑器、可视化搭建、试玩页 | `fly::FrontendPage` 经 `Panel::frontend_page` 注册 |
| 弹窗要宽一点 | `Action::modal_size` 或 `Modal::size`，取 `sdui::OverlaySize` |
| 弹窗里列一批条目 | `Modal::schema` 里放 `sdui::RepeatableEntry`（`RepeatableEntry::compact_table`），风险说明放 `sdui::Alert` |

## 默认值陷阱

- 仪表盘里 `sdui::StatWidget` 和 `fly::TableWidget` 默认占整行。单张统计卡要与别的卡并排时写 `.column_span(1u8)`。同一个 `sdui::StatWidget` 放进 `PageGrid::stat_widget` 时默认占 4/12。
- `Code::block` 是整块灰底，单元格和行内列表用 `Code::inline`。`Code::copyable` 只对块形态生效，行内复制另放 `sdui::CopyButton`。
- `fly::TableWidget` 是仪表盘卡片，列只有文本、自定义渲染和复制。要徽标列、日期列、链接列或窄屏堆叠，用 `Table::static_rows`，它不能直接当仪表盘部件。
- `sdui::Stack` 自身不带最小宽度 0。它放在网格或弹性格子里又装宽表时，会撑出整页横向滚动。宽表直接交给 `PageBody::component` 或 `PageGrid::schema`，不再套手写或嵌套的纵向容器，并在 375px 宽实测。
- 行跳转用 `Table::record_url`（资源列表默认已整行可点）。主列是这一行的名字，用 `TextColumn::record_title` 指定，主列不写自己的 `url`。链接色只给去别处的链接，行尾不放「查看」。见[行点击的写法](../../../crates/livecell/docs/SDUI-TABLES.md#行点击的写法)。
- 表格长文本用 `TextColumn::truncate`，按列宽截断。`limit(n)` 按字符数切，与列宽无关。

## 页面选型顺序

动手前先用一句话答出：**谁在什么对象上，看到什么后，要做哪一个决定**。这句话决定第一屏，再按下面顺序选择入口：

| 顺序 | 业务场景 | 优先选用的现有入口 | 何时换入口 |
| --- | --- | --- | --- |
| 1 | 在一批对象中查找、处理某一条 | `Panel` 或 `Cluster` 下的 `fly::ResourceContract`（列表、详情、编辑） | 没有单条主对象、多个数据源共同支持一个任务时，考虑 `fly::PageContract` |
| 2 | 新建与修改同一对象 | 共享 `form()`；差异小用操作条件，结构不同时覆写 `ResourceContract::form_for`，按 `fly::FormScope` 返回 | 多步且前一步决定后一步才用 `sdui::Wizard` |
| 3 | 只读查询与业务判断 | 简单对象用 `infolist()`，有重点与分组用 `detail()` 与 `record_heading`（常规详情条目自动投影，仅极端动态分支或脱敏需 `detail_fields()`） | 需挂单张子列表先用 `embedded_relations`；多表混排再评估自定义宿主 |
| 4 | 改状态、填理由、二次确认 | 指定页面、记录或批量作用域的 `fly::ResourceAction`；少量值看 `ResourceAction::quick_edit` | 需对照多组数据、编辑长集合或 10 个以上控件时用独立编辑页 |
| 5 | 按维度改规则并看预览 | `fly::PageContract` 组合 `fly::PageTabs`、`fly::FlyForm`、`fly::FlyTable`、`fly::PageBody` | 简单元数据设置先看 `SettingsPage<T>` |
| 6 | 看趋势与指标再下钻 | `fly::DashboardContract` 与统计、图表、`fly::TableWidget` 卡片 | 主任务是逐条处理记录时回列表；混合表单与专用操作换 `fly::PageContract` |
| 7 | 只改某个资源的一页 | 先用配置、页头、局部钩子；需独立生命周期用 `Panel::resource_page_override` | 覆写前列出须保留的授权、回跳、错误与刷新行为 |

三组易混淆概念：

- **页签**：`sdui::Tabs` 组织内容（可用 `persist_tab().location(...)` 保留查询参数）；`fly::PageTabs` 同步 URL 业务维度；`EmbeddedRelation` 管理父记录下的子列表。先问是分内容、切维度，还是管子资源。
- **表**：几行说明用只读条目或 `Table::static_rows`；指标摘要用 `fly::TableWidget`；独立筛选分页用 `fly::FlyTable`；沿用资源动作、路由与授权保留 `ListPage`。`PageGrid::table` 收的是 `fly::TableWidget`，不是互动列表。
- **表单状态**：资源新建、编辑、行内编辑与动作弹窗各有校验与提交来源；自定义页 `fly::FlyForm` 另有作用域。字段定义可复用，写入范围须按入口选。

## 四条简洁交互原则

1. **即时生效**：能就地完成的操作不强加二次跳转或人工同步步骤。
2. **系统自做**：资源写操作优先用 `audit_entity()` 开启自动审计并挂通用修改记录子表；无注册项的系统页默认隐藏导航。
3. **按可逆性与影响面定摩擦**：可逆轻操作低摩擦；高危表单保存用 `fly::FormConfirm`，批量与高危动作加 `ResourceAction::with_preview` 两步预演；行内开关、下拉与动作确认保持单一事实源。
4. **统一心智模型**：列表、表单、详情、仪表盘与自定义页沿用一致的页头、3 键平铺上限、边距与错误呈现约定。

## 建议源码拆分

沿用 `kxed::plugins::livecell` 与项目已有 `src/admin/` 目录：小资源留单文件；需要拆分时按 `admin/<对象>/{mod,form,detail,table,relations,actions,tests}.rs` 拆分，已有 `members.rs` 加 `member_view.rs` 这类结构就地扩展。
