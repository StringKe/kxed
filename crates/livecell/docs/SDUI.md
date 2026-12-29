# SDUI 组件库

在 [Livecell](LIVECELL.md) 中声明表单、表格和页面。启用 [`sdui` 特性](../README.md#分层与-feature)，示例片段省略 `use kxed_livecell::sdui::*;`。可运行工程见 [livecell-foundation](../../../examples/livecell-foundation/README.md)。

| 要做什么 | 组件和示例 |
| --- | --- |
| 读写表单、绑定动作与校验 | [表单与动作](SDUI-FORMS.md) |
| 选择日期、编辑文本、编辑树形数据 | [字段与选择器](SDUI-FIELDS.md) |
| 排序、筛选、翻页与批量编辑 | [表格与批量操作](SDUI-TABLES.md) |
| 显示详情、趋势与分析结果 | [详情与图表](SDUI-CHARTS.md) |
| 组合卡片、列表和分步页面 | [数据展示与分页](SDUI-DISPLAY.md) |
| 导航、弹窗、提示与错误处理 | [导航与反馈](SDUI-LAYOUT.md) |
| 调整语言、颜色与控件尺寸 | [语言](#界面语言) · [设计系统](#设计系统) · [样式与资产](#样式与资产) |
| 编写自有控件 | [组件扩展指南](LIVECELL-COMPONENT.md) |
| 联动多个输入框 | [本地显隐](SDUI-FORMS.md#本地联动-visible_when) · [服务端回调](SDUI-FORMS.md#服务端字段变化回调) · [校验范围](SDUI-FORMS.md#校验与提交面) |
| 在列表里改状态 | [动作列与编辑列](SDUI-TABLES.md#动作驱动列与行内编辑) · [Fly 的动作位置](FLY.md#列表动作列自动桥接与折叠布局) |
| 管理大列表 | [三种分页](SDUI-TABLES.md#数据源和分页) · [筛选器](SDUI-TABLES.md#筛选器) · [刷新失败与重试](SDUI-TABLES.md#加载和错误状态) |

## Schema 与求值

`Schema` 保存组件声明，`ClosureCtx` 提供当前用户、字段值与渲染阶段。动态显示条件、标签和格式在渲染时求值。[基础表单示例](SDUI-FORMS.md#schema-与求值)

### 字段事件

按输入、失焦或提交选择同步时机。输入法选词期间不发送中间值。需要在服务端派生字段时，用 `FormState::on_change` 处理同步后的值。[事件和节流](SDUI-FORMS.md#字段事件)

### 校验与提交面

独立表单用 `Rule`、`Validator` 和 `Dehydrator`。绑定 Procedure 的表单在输入类型上声明 garde 规则。[提交字段范围](SDUI-FORMS.md#校验与提交面) · [绑定表单](SDUI-FORMS.md#绑定-procedure-的表单)

### 客户端校验

浏览器在失焦和提交时检查可等价执行的规则。持久化前始终由服务端复核。[支持的规则](SDUI-FORMS.md#客户端校验)

### 本地先行的渲染属性

选择类控件可先改变选中样式，再按服务端结果刷新。[值和状态属性](SDUI-FORMS.md#本地先行的渲染属性)

### 本地联动 visible_when

根据同页字段值切换显隐，用 `visible_when` 或 `hidden_when`。依赖的字段须在本页渲染。需要由服务端控制整组内容时，用 `Section::visible`，并让依赖字段及时同步。需要保密的数据在服务端授权后再取。[联动示例](SDUI-FORMS.md#本地联动-visible_when)

### 绑定 procedure 的动作

用 `Action::run` 或 `Popconfirm::run` 绑定 mutation。[参数和结果](SDUI-FORMS.md#绑定-procedure-的动作)

### 认证表单

[登录与验证表单](SDUI-FORMS.md#认证表单)负责输入和显示错误。[账户服务](FLY.md#账户与会话)负责校验身份和签发会话。

## 选择器字段

多选项用 `Transfer`，上下级选项用 `Cascader`，文本候选用 `Mentions` 或 `Autocomplete`。[远程候选与校验](SDUI-FIELDS.md#选择器字段)

### 编辑器字段

三种编辑器都以字符串提交，富文本提交 HTML。输出 HTML 时需按类型过滤。[编辑器示例](SDUI-FIELDS.md#编辑器字段) · [富文本正文](SDUI-FIELDS.md#富文本正文) · [输出过滤](SDUI-FIELDS.md#输出过滤)

### PinInput 与 MaskInput

验证码按位输入用 `PinInput`。带固定格式的号码用 `MaskInput`，默认提交含分隔符的字符串。[掩码和提交格式](SDUI-FIELDS.md#pininput-与-maskinput)

### 日期字段

用 `DatePicker` 选单日，`DateTimePicker` 选时刻，`RangePicker` 选起止日期。[日历和范围](SDUI-FIELDS.md#日期字段)

### 树与 TreeSelect

`Tree` 支持搜索、勾选和拖拽。表单下拉用 `TreeSelect`，两者共享 `TreeState`。[树形交互](SDUI-FIELDS.md#树与-treeselect)

## 表格

`TableState` 保存查询与当前页，`RecordSource` 在页面事件中异步取数。列的渲染只使用已取回的数据。[分页和排序](SDUI-TABLES.md#表格) · [错误状态](SDUI-TABLES.md#加载和错误状态)

### 批量操作条

`ActionBar` 只在有选中记录时出现。服务端逐条检查目标记录的权限。[全选和清除](SDUI-TABLES.md#批量操作条)

### 列表 procedure 作为表格数据源

用 `ctx.records` 绑定列表查询。分组汇总、树形子行或展开行预取需要自定义 `RecordSource`。[参数映射](SDUI-TABLES.md#列表-procedure-作为表格数据源)

## 只读详情与仪表盘

`Infolist` 用于单条记录，`Widgets` 排列指标与图表。[详情与图表](SDUI-CHARTS.md) · [Fly 异步加载](FLY.md#仪表盘)

### 高级分析图谱、热力图叠加层与客户端岛屿（JsIsland）

数据序列用 `ChartWidget`，点击分布用 `HeatmapOverlay`。用 `JsIsland` 管理第三方脚本的 DOM。[图表示例](SDUI-CHARTS.md#高级分析图谱热力图叠加层与客户端岛屿jsisland)

## 数据展示组件

`Timeline` 按时间展示记录，`JsonView` 展开树形数据，`Card` 组合图文和动作。[展示组件](SDUI-DISPLAY.md)

### 分页

`Table` 与 `List` 已管理分页。自定义查询用 `Pagination` 与 `PaginationState`。[独立分页](SDUI-DISPLAY.md#分页)

### 折叠、页签与步骤

可展开的内容用 `Collapse`，并列内容用 `Tabs`。分步填写用 `Wizard`，只读进度用 `FlowSteps`。[可交互步骤](SDUI-DISPLAY.md#折叠页签与步骤)

## 布局与导航

`PanelLayout` 控制侧栏、顶栏和内容区。需要权限的导航项在 `mount` 中异步筛选。[导航实现](SDUI-LAYOUT.md#布局与导航)

### 页面文案与 Document

`Document` 管理页面元信息和 HTML 插槽，`ViewerProfile` 提供用户资料。[页面设置](SDUI-LAYOUT.md#页面文案与-document)

### 容器外观

嵌套容器用 `Surface::Auto` 避免叠加边框。[容器选项](SDUI-LAYOUT.md#容器外观)

### 反馈

加载时给出占位，字段错误就近显示，区块失败用 `Alert`，需处理的后台结果保留通知。[状态和通知](SDUI-LAYOUT.md#反馈)

### 浮层

解释控件用 `Tooltip`，就地确认用 `Popconfirm`，补充表单用 `Drawer` 或 `Modal`。[浮层及焦点管理](SDUI-LAYOUT.md#浮层) · [菜单](SDUI-LAYOUT.md#menu)

## 界面语言

SDUI 内置 `en`、`hi` 与 `zh-CN` 三份 Fluent（FTL）文案目录（`kxed_livecell::sdui::i18n::SOURCES`），所有内置默认文案（`sdui-*` 键）在渲染与事件校验时按页面语言自动解析。

调用 `viewer_locale()` 后，数值与货币按访问者当前语言由 ICU4X 格式化（见 [kxed-i18n 的数字、金额与日期](../../i18n/README.md#数字金额与日期)）。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{NumberColumn, Stat};

let revenue = Stat::number("Revenue", 1234.5).currency("USD").viewer_locale();
let amount = NumberColumn::make("amount").currency("USD").viewer_locale();
```

| 场景 | API 与查找规则 |
| --- | --- |
| 应用文案注册 | `Builtin::new`（`I18nError::Duplicate`），调 `with_messages` 叠在 `catalog_builder()` 上（见 [Livecell 界面语言](LIVECELL.md#界面语言)） |
| 文案回退顺序 | 先查应用目录当前页面语言 -> SDUI 内置目录 -> 英文兜底。浏览器 runtime 的六组 `livecell-*` 提示由引擎按相同顺序注入（见 [Livecell 内置提示的文案](LIVECELL.md#内置提示的文案)） |
| 上下文读取 | 各 `*Ctx` 实现 `PageLanguage`，传给 `MESSAGES.text`、`Builtin::text_with`、`BuiltinMessage::text`、`RecordError::localized_message`、`Validator::run_localized` |
| 页面外语言 | 脱离上下文用 `MountCtx::language()` 或 `Language::from(locale)`（见 [Livecell 页面之外的界面语言](LIVECELL.md#页面之外的界面语言)） |
| `Builtin` 与 `Text` | `Builtin::text` 查内置与应用目录（`i18n::builtin_text`）。`Text::resolve`/`ctx.t` 仅查应用目录（`i18n::app_text`），解析 `sdui-*` 需调 `ClosureCtx::text(&text)` |
| 通知与校验 | `NotificationTheme` 解 `sdui-notification-close`（含 `close_label`、`render_localized`、`new_localized`）。`FormState::submit` 与 `Validator::report` 按页面语言输出 |

## 设计系统

控件共用 [tokens.css](../web/src/foundation/tokens.css)（基础与语义层）和 [tokens-components.css](../web/src/foundation/tokens-components.css)（组件层）。Fly 后台另按[页面规范](FLY-DESIGN.md)确定信息层级。

### 响应式断点

断点只有 36rem、48rem、62rem、75rem、88rem 五档，单位统一写 `rem`。窄屏布局以 36rem 为界（表格堆叠成卡片、筛选抽屉、通知滑入方向），导航收进抽屉以 48rem 为界。栅格 `_sm`、`_md`、`_lg` 分别从 48rem、62rem、75rem 起生效，看的是所在容器的宽度：页面里是 `body`，弹窗与抽屉里是正文区。`@media` 与 `@container` 的宽度条件只写 `(width < N)` 和 `(width >= N)`，同一档上的两条规则不会同时命中。

[表单默认的两列](SDUI-FORMS.md#表单列数)不按断点切换：容器放得下两个 18rem 宽的列就排两列，否则一列。

### Token 分层

组件样式仅允许引用语义层与组件层变量，禁止手写颜色、几何尺寸、字号、时长或层级字面量，也不得自建 `@keyframes`（门禁细则见 [CSS token 检查](#css-token-检查)）。

| 层 | 内容 | 谁能引用 |
|---|---|---|
| 基础 | `--kxed-<color>-0..9`、`--kxed-space-*`、`--kxed-font-size-*`、`--kxed-line-height-*`、`--kxed-radius-*`、`--kxed-shadow-*`、`--kxed-duration-*`、`--kxed-ease-*` | 只有语义层 |
| 语义（状态色） | `--kxed-primary`、`-danger`、`-success`、`-warning`、`-info` 及其 `-hover`、`-light`、`-light-color`、`-text`、`-fg` | 组件只引用语义层 |
| 语义（表面与控件） | `--kxed-body`、`-surface`、`-subtle`、`-border`、`-divider`、`-muted`、`-disabled*`、`--kxed-control-*`、`--kxed-z-*`、`--kxed-motion-*` | 组件只引用语义层 |
| 组件（`tokens-components.css`；基础与语义层在 `tokens.css`） | `--kxed-button-tier-height`、`--kxed-button-tier-px`、`--kxed-check-size`、`--kxed-switch-width`、`--kxed-pill-height`、`--kxed-input-height`、`--kxed-table-cell-y/x` 等 | 只由 `data-kxed-size` 或 `data-density` 赋值 |

### 用变量调整组件

下面的变量留给应用赋值。没有赋值时用默认值，赋值后盖过组件的尺寸档。

| 变量 | 默认值 | 作用 |
| --- | --- | --- |
| `--kxed-button-height` | 尺寸档的高度 | 按钮的最小高度，加载圈随它缩放。`ActionIcon` 不读它 |
| `--kxed-button-font-size` | 尺寸档的字号 | 按钮字号 |
| `--kxed-button-px` | 尺寸档的内边距 | 按钮左右内边距，要带单位，如 `0px`。只能写在按钮元素上 |
| `--kxed-close-size` | 尺寸档的边长 | 关闭键边长。只能写在关闭键元素上 |
| `--kxed-input-border` | `var(--kxed-control-border)` | 输入框的边框色。聚焦与出错时的颜色不受影响 |
| `--kxed-input-bg` | `var(--kxed-surface)` | 输入框的底色。禁用时的底色不受影响 |
| `--kxed-input-min-width` | `0` | 单行输入框、下拉与多行输入框的最小宽度 |
| `--kxed-surface-pad` | `Section`、`Infolist` 是 `--kxed-space-5`，`Tabs` 是 `--kxed-space-4`，`Fieldset` 上 `--kxed-spacing-xs`、其余三边 `--kxed-spacing-lg` | 这四种容器有外框时的内边距。嵌在别的容器里的显式卡片固定为 `--kxed-space-3` |
| `--kxed-card-pad` | 尺寸档的内边距 | `Card` 的内边距，`CardSection` 的外扩量随它变 |
| `--kxed-collapse-pad-x` | `var(--kxed-spacing-md)` | 折叠面板的左右内边距。嵌套的折叠面板不继承 |
| `--kxed-collapse-column-gap` | `var(--kxed-space-3)` | 折叠面板正文的列间距。嵌套的折叠面板不继承 |
| `--kxed-widgets-track` | `26rem` | 仪表盘卡片一列的最小宽度 |
| `--kxed-table-pad-x`、`--kxed-table-pad-y` | 密度档的留白 | 表格、列表与带框详情列表单元格的左右、上下留白 |
| `--kxed-table-border`、`--kxed-table-frame-bg` | `0`、`transparent` | 表格滚动区的外框与底色。后台资源页与仪表盘卡片已经在各自的容器上赋值，要改就写在 `.kxed-resource-page-body` 或 `.kxed-widget-body` 上 |
| `--kxed-table-radius`、`--kxed-table-inner-radius` | `0px` | 表格外框的圆角，以及贴边单元格的内圆角。内圆角比外圆角小一个边框宽 |
| `--kxed-query-cols` | `3`，字段少时按字段数 | 查询筛选的列数上限，写在 `.kxed-query-filter` 上 |
| `--kxed-sidebar-width`、`--kxed-sidebar-collapsed` | Side 布局 `16rem`、Mix 布局 `13.75rem`；`4rem` | 侧栏展开与折叠时的宽度 |
| `--kxed-sidebar-gap`、`--kxed-navigation-gap` | `var(--kxed-space-4)`，Fly 后台是 `var(--kxed-space-3)` | 侧栏各段的间距、导航分组的间距 |
| `--kxed-panel-gap` | `var(--kxed-space-5)`，手机宽度 `var(--kxed-space-4)` | 后台内容区的内边距与块间距 |
| `--kxed-nav-icon-color`、`--kxed-nav-icon-hover`、`--kxed-nav-icon-active` | 跟随条目文字；Fly 后台分别是 `--kxed-muted`、`--kxed-text`、`--kxed-primary-light-color` | 侧栏导航图标的颜色 |
| `--kxed-page-heading-font-size`、`--kxed-page-heading-line-height` | `xl` 档；Fly 后台是 `lg` 档 | 资源页标题的字号与行高 |
| `--kxed-badge-white-space`、`--kxed-badge-max-width` | `nowrap`、`none` | 徽章是否换行与最大宽度 |
| `--kxed-alert-block-size`、`--kxed-alert-pad` | `auto`、`var(--kxed-space-4)` | `Alert` 的高度与内边距 |
| `--kxed-alert-overflow`、`--kxed-alert-white-space`、`--kxed-alert-text-overflow` | `visible`、`inherit`、`clip` | `Alert` 标题与说明超长时的处理 |
| `--kxed-notification-accent`、`--kxed-notification-fg` | `var(--kxed-primary)`、`var(--kxed-primary-fg)` | 没有级别的通知的色条、图标底色与图标颜色 |
| `--kxed-json-inline-size`、`--kxed-json-border`、`--kxed-json-radius`、`--kxed-json-bg` | `auto`、`none`、`0`、`transparent` | JSON 视图的宽度、外框、圆角与底色 |
| `--kxed-json-pad-top`、`--kxed-json-pad-bottom`、`--kxed-json-pad-start` | `0` | JSON 视图的内边距 |

除标明「只能写在」和「写在」某个元素的以外，都可以写在任意外层容器上，对里面全部同类组件生效。Fly 后台给出的默认值写在 `.kxed-fly` 上，要改就写在 `.kxed-fly` 或它里面的容器上：

```css
.checkout-panel {
  --kxed-button-height: 3rem;
  --kxed-surface-pad: var(--kxed-space-4);
}
```

值会一直继承到内层容器。只想改一个组件时，在内层把变量设回 `initial`。

### 尺寸体系

常规控件用 `Size::Xs`、`Sm`、`Md`、`Lg`、`Xl`，默认 `Sm`。`Size::apply` 和 `Size::data_value()` 对应 `data-kxed-size`，`Sm` 省略该属性。按钮另有 `CompactXs` 至 `CompactXl`，`ActionIcon` 另有 `InputXs` 至 `InputXl`，与输入控件等高。浮层宽度单独用 `OverlaySize` 的 `Sm`、`Md`、`Lg`、`Xl`、`Full`，对应 `data-kxed-overlay-size`。

- **继承与隔离** `data-kxed-size` 仅作用于控件自身或字段外壳、表格工具条、分页条等直接宿主，Modal/Drawer 宽度、Wizard 步骤条与 Card/Timeline 外壳档位不会污染内部正文控件。
- **大尺寸** 并非每个组件都有五套尺寸。有大尺寸的组件见下表，其他组件通常沿用 `Md`。具体映射见 [Size](../src/sdui/schema/theme/sizing.rs)。

表内尺寸按根字号 16px 折算。未单独指定时，控件圆角读 `--kxed-radius`，默认 `md`（8px）。字号和行高分别读同档 `--kxed-font-size-*` 和 `--kxed-line-height-*`，自定义主题会改变实际尺寸。

| 控件 | xs | sm（默认） | md | 圆角 | 字号与行高 | 说明 |
|---|---|---|---|---|---|---|
| Button、ActionGroup 触发器、工具条按钮、筛选 summary、LightFilter 触发器 | 30 | 36 | 42 | `--kxed-radius` 8 | xs 12、sm 14、md 16、lg 18、xl 20，行高 1，字重 600 | lg 50、xl 60。左右内边距 xs 到 xl 为 14/18/22/26/32。紧凑档 compact-xs 到 compact-xl 高 22/26/30/34/40、内边距 7/8/10/12/14，字号同名档。高读 `--kxed-control-height-*`，内边距读 `--kxed-button-px-*`。筛选触发器读工具条 `--kxed-input-height` |
| ActionIcon（`ActionIcon::make` 与 `hidden_label` 触发器） | 18 | 22 | 28 | md 8 | 图标 xs、sm 14，md 16，lg、xl 20 | 默认 md；lg 34、xl 44，读 `--kxed-icon-button-*`。`Size::InputXs` 到 `InputXl` 为 30/36/42/50/60，与同名按钮、输入等高，图标 input-xs、input-sm 16，其余 20；紧凑档取同名常规档。位置默认：表格行内 subtle sm，页头 default input-sm，批量操作条 default lg |
| TextInput、Select、Textarea 最小高、DatePicker、NumberInput、TagsInput、TreeSelect、Autocomplete、Cascader、ColorInput、PinInput、搜索与账户输入 | 30 | 36 | 42 | md 8 | xs 12、sm 14、md 16、lg 18、xl 20 | lg 50、xl 60。`box-sizing: border-box`，高度读 `--kxed-input-height`，左右内边距读 `--kxed-input-px`，为高度的 1/3 |
| DatePicker 月历的日期格子、月份与年份格子、标题与导航按钮 | 30 | 36 | 42 | md 8 | 日格为边长除以 2.8，其余 xs 12、sm 14、md 16 | 高读 `--kxed-day-size`，lg 48、xl 54。面板按网格取宽，不随触发框拉伸 |
| SegmentedControl（含主题切换） | 30 | 36 | 42 | 外壳 8、指示块 4 | 同输入 | lg 50、xl 60。外壳内边距 4，选项高等于 control-height 减 8，左右内边距 xs 到 xl 为 6/10/14/16/20，相邻未选项之间有分隔线 |
| 字段标题 label | - | - | - | - | xs 12、sm 14、md 16（lg 18、xl 20），字重 600 | 随字段档位。说明与错误 xs 到 xl 为 10/12/14/16/18，hint 固定 12 |
| Checkbox、Radio、表头全选、Cascader 与 Tree 勾选 | 16 | 20 | 24 | 4 / 50% | 选项文字与旁侧 label 同输入档，label 行高等于方框边长 | lg 30、xl 36。边长读 `--kxed-check-size-*`（以 `input.kxed-checkbox` 为准）。Radio 圆点 xs 到 xl 为 6/8/10/14/16，读 `--kxed-radio-dot-*`。不在字段里取默认档，菜单内取 xs |
| Switch 轨道 | 32×16 | 38×20 | 46×24 | pill | label 同 Checkbox | lg 56×30、xl 72×36。宽读 `--kxed-switch-width-*`，高读 `--kxed-check-size-*`，拇指 12/14/18/22/28 读 `--kxed-switch-thumb-*`，拇指边距 2/2.5/3/3/3.5 读 `--kxed-switch-pad-*`，定义于 `tokens-components.css`。关闭轨道 gray-3（暗色 dark-5），拇指中心有轨道色圆点，直径为拇指的 40%；禁用态轨道 gray-2、拇指 gray-0，不改透明度；暗色下关闭的轨道 dark-4、描边 dark-3、拇指 dark-2，打开的轨道 dark-3、拇指 dark-0，读 `--kxed-switch-disabled*`。表格行内开关固定 sm 档 38×20 |
| Badge（默认 md） | 16 | 18 | 20 | pill | 9/10/11（lg 13、xl 16），字重 600 | lg 26、xl 32。左右内边距 xs 到 xl 为 6/8/10/12/16，读 `--kxed-badge-*`。`data-kxed-size` 各档都写 |
| Tag、TagsInput、Cascader 与 TreeSelect 的已选项 | 18 | 22 | 25 | `--kxed-radius-pill` | 10/12/14（lg 16、xl 18），字重 400 | lg 28、xl 32。左右内边距 0.8em，读 `--kxed-pill-*`。已选项随字段外壳档位 |
| Burger 根元素边长 | 22 | 28 | 34 | 无 | - | lg 44、xl 52。线条宽 12/18/24/34/42 加 `--kxed-spacing-xs` 10，线粗为线宽的 1/12，不读控件高度 |
| Avatar（默认 md） | 16 | 26 | 38 | 50%（`square()` 8） | 边长除以 2.5，字重 700 | lg 56、xl 84，读 `--kxed-avatar-size-*`。`data-kxed-size` 各档都写；没指定颜色时取灰色。`UserMenu` 触发器头像取 sm |
| Spin 加载环（默认 md） | 18 | 22 | 36 | 50% | - | lg 44、xl 58。读 `--kxed-spin-size-*`，环宽是边长的 1/8 |
| Progress 线型轨道（默认 md） | 3 | 5 | 8 | md 8 | - | lg 12、xl 16，读 `--kxed-progress-size-*`。`data-kxed-size` 各档都写 |
| Progress 环形与仪表盘、RingProgress | 80 | 100 | 120 | - | 中心文字随正文 | lg 140、xl 160 |
| Descriptions（默认 sm） | 12 | 14 | 16 | - | 字号即本行数值 | lg 18、xl 20。无格子时档位只改字号与行高，间距固定 12。`Surface::Card` 与 `Surface::Filled` 用 `density(TableDensity)` |
| Chip | 23 | 28 | 32 | pill | 同输入 | lg 36、xl 40，读 `--kxed-chip-*`。未选中浅灰底、选中主色实心，药丸画在 label 上，校验失败时未选中药丸换危险色边框 |
| Rating 星号 | 14 | 18 | 20 | - | 字号即星号边长 | lg 28、xl 32。`--kxed-rating-size` 取 `--kxed-rating-size-xs..xl`，星间距 0，悬停那颗星放大到 1.1 倍 |
| Skeleton 按钮与输入占位 | 30 | 36 | 42 | md 8 | - | lg 50、xl 60。读 `--kxed-input-height`，与替代的控件同高 |
| Pagination 页码（默认 md） | 22 | 26 | 32 | md 8 | xs 12、sm 14、md 16（lg 18、xl 20） | lg 38、xl 44，读 `--kxed-pagination-size-*`。页码、条数下拉与跳页输入同档，总数文案固定 14。表格底栏与列表翻页固定 md；36rem 以下 xs 到 md 档不低于 36。`data-kxed-size` 各档都写 |
| 关闭、移除与清除键（`sdui::close_button`） | 18 | 22 | 28 | md 8 | 叉号占按钮 70% | lg 34、xl 44，读 `--kxed-icon-button-xs..xl`。默认 md，`data-kxed-size` 各档都写；`CloseVariant::Subtle` 悬停出浅底，`Transparent` 不出底色；禁用时不透明度 0.6。Modal、Drawer、通知与侧栏关闭取 md，页签关闭与 Transfer 移除取 sm，输入框清除键随字段档位取 transparent。通知叉号 16、Alert 关闭键 20 且叉号 16。已选项移除键撑满标签高、宽至少 2em、只圆行末两角，在输入框里不进 Tab 序（键盘用 Backspace），独立 `Tag` 的移除键可聚焦。用法：`close_button(label, Size::Md, CloseVariant::Subtle, extra)`，`extra` 的 class 追加在 `kxed-close-button` 之后，其余属性原样合并 |
| 页签新增键 | - | 28 | - | md 8 | - | `--kxed-icon-button-md` |
| 字段内小按钮（Repeater/KeyValue/Builder 条目键、文件行动作） | 22 | 28 | 34 | md 8 | 同输入，字重 600 | 高为字段 `--kxed-input-height` 减 `--kxed-space-2` |
| 输入框 section 里的图标键（密码显示键、字段复制键） | 22 | 26 | 28 | md 8 | 图标 16/20/22 | lg 32、xl 40，图标 lg 24、xl 28，读 `--kxed-section-action-size-*` 与 `--kxed-section-action-glyph-*`。正方形 subtle gray ActionIcon，在输入框外框以内的右侧 section 里居中，无底色。字段复制键可用 Tab 聚焦，密码显示键不进 Tab 序。密码显示键由 `revealable` 与 `AccountInput` 共用，`TextInput::password()` 与 `SecretInput` 默认带，`revealable_if(false)` 关掉；鼠标点击后焦点留在输入框，输入框禁用时不渲染；字段复制键在 `copyable()` 且有值时出现，排在 `suffix` 之后 |
| Tabs 页签 | 30 | 36 | 42 | 顶部两角 8 | xs 12、sm 14、md 16，行高 1 | 高读 `--kxed-control-height-*`，横向内边距 xs 12、sm 16、md 24；`compact()` 收紧页签条与面板间距，`contained()` 保留浅底头部栏与卡片边界 |
| 下拉菜单项 | 30 | 32 | 40 | md 8 | xs 12、sm 14、md 16 | 分别读 `--kxed-control-height-xs`、`--kxed-row-height-dense`、`--kxed-row-height-default`，横向内边距 12 |
| Combobox 选项 | - | - | - | md 8 | xs 12、sm 14、md 16，字重 400 | 高由行高 1.55 加内边距得出。纵向内边距 xs 到 xl 为 4/6/8/10/14，横向 8/10/12/16/20。下拉列表最高 220，级联列与级联搜索结果最高 260 |
| Transfer 行 | - | 32 | - | md 8 | 14，字重 400 | `--kxed-row-height-dense`，纵向内边距 0、横向 8 |
| 树行 | - | 32 | - | md 8 | 16，字重 400 | `--kxed-row-height-dense`，横向内边距 8，层级缩进 20，展开键另算。树无悬停底色，选中行是中性底色、文字不变；树形选择下拉里字号随字段档位（12/14/16/18/20），悬停与选中随其他下拉 |
| Slider（默认 md） | 8 | 12 | 16 | 拇指 50%、轨道 pill | - | 上列为拇指直径，lg 20、xl 24；轨道高是拇指的一半，读 `--kxed-slider-size-*`。档位只改滑块，不改字段标题。RTL 下已选段从右起画 |
| 侧边导航项 | - | 32 | - | md 8 | 14，选中字重 600 | `--kxed-row-height-dense`，最小高；子项缩进 20，禁用项不透明度 0.4。账户页导航的圆角与选中样式相同 |
| 表格行内操作 | - | 22 | - | md 8 | 12 | `Size::CompactXs` 的 subtle 按钮，没写变体与尺寸的行内动作取这个位置默认，删除与「更多」为灰色。空态与报错区动作（`.kxed-table-state-actions`）按自身档位显示 |
| Wizard 步骤序号 | 34 | 36 | 42 | 50% | xs 12、sm 14、md 16（lg 18、xl 20） | 默认 md。lg 48、xl 52，读 `--kxed-step-icon-*`；`FlowSteps` 固定 md |
| 折叠面板标题行 | 42 | 49 | 60 | md 8 | xs 14、sm 16、md 18 | 行高 1.55 加上下内边距 `--kxed-spacing-xs/sm/md`，左右内边距 16。缺省档 sm |
| Card 头部最小高 / 内边距（默认 md） | 40 / 10 | 44 / 12 | 48 / 16 | md 8 | 标题 xs、sm 取 14，md 取 16（lg、xl 取 18） | lg 56 / 20、xl 64 / 32。读 `--kxed-card-header-height-*`（extra 控件保持默认档），内边距 `--kxed-spacing-*`。`data-kxed-size` 各档都写 |
| Timeline 圆点 | 16 | 20 | 24 | 50% | xs 12、sm 16、md 18 | 圆点读 `--kxed-timeline-bullet-size-sm/md/lg`，条目最小高读 dense/default/comfortable，间距 xs 16、其余 32。没指定颜色的圆点是分隔线色，连线贯通到下一项 |
| Modal | - | - | - | md 8 | - | 宽度按 `OverlaySize`：Sm 380、Md 440（默认）、Lg 620、Xl 780。内边距 16，标题栏 60，shadow-xl，与 Drawer 共用宽度阶梯 |
| Drawer | - | - | - | 0 | - | 宽度同 Modal，另有 Full。头部最小高 60（`--kxed-drawer-header-height`），内边距 16 |

- **按压反馈** 按钮、关闭键、图标键与分页控件（含当前页）按下下移 `--kxed-press-shift`（1px），底色保持 hover 色；禁用时不响应。页签、分段、Chip、ToggleButtons、日历、输入类触发器、菜单项、选项与导航项没有按下反馈。定义于 `buttons.css`。
- **行内样式约束** 行内 `style` 同样禁止手写几何字面量（如圆形图片挂 `kxed-infolist-image-circle` 读 `--kxed-radius-pill`）。

表格、列表与带格子的 `Descriptions` 用 `TableDensity` 控制单元格内边距。内容换行、徽章和行操作都会影响实际行高。嵌套表可以用 `toolbar_size(Size::Xs)` 单独收紧工具栏。[tables.css](../web/src/components/table/tables.css) 对普通表格的中等密度有专门规则。

| `TableDensity` | `data-density` | 表格纵向 / 横向 | 列表、带格子的详情纵向 / 横向 |
| --- | --- | --- | --- |
| `Small` | `small` | 4 / 8 | 4 / 8 |
| `Middle`（默认） | `middle` | 7 / 10 | 8 / 12 |
| `Large` | `large` | 12 / 16 | 12 / 16 |

### 间距与字阶

| 场景 | 取值 |
|---|---|
| label 与控件、label 与说明 | 可见 label 与控件隔 `--kxed-field-label-gap`（6px），说明紧接 label，错误与控件隔 `--kxed-field-meta-gap`（4px）；`inline_label()` 切换为左右两栏，八槽位同行容器与布尔字段 `hint` 排布见[字段外壳与槽位排布](SDUI-LAYOUT.md#字段外壳与槽位排布) |
| 纵向相邻的字段 | `--kxed-form-row-gap`（即 `--kxed-space-5`，24） |
| 行内选项之间 | `--kxed-space-3` 或 `--kxed-space-5` |
| 按钮组、工具条里的控件之间 | `--kxed-space-2`（8） |
| 卡片、Widget、列表卡片内边距 | `--kxed-space-4`，头部最小高 48（`--kxed-card-header-height-md`）。Card 的 sm 与 lg 档见尺寸表 |
| 表单 Section、查询区内边距 | `--kxed-space-5`（24） |
| Fieldset 内边距 | 上 `--kxed-spacing-xs`（10），左右与下 `--kxed-spacing-lg`（20）；标题 14px，骑在外框线上。资源表单里与 Section 混排时左右取 24，与分节内的字段同列 |
| 区块之间、页头与页体、桌面页边距 | `--kxed-space-5`，窄屏页边距 `--kxed-space-4` |

常用的 `xs`、`sm`、`md`、`lg`、`xl` 字号依次为 12、14、16、18、20px，行高倍数依次为 1.4、1.45、1.55、1.6、1.65。普通正文用 `--kxed-font-size-body` 和 `--kxed-line-height-body`，默认取 `md`。Fly 外壳取 `sm`。标题另有 `h1` 至 `h6` 变量。

字重取 `--kxed-font-weight-regular`（400）、`medium`（600）或 `bold`（700）。按钮、标签、名称列、选中页签、表头、徽章通常用 `medium`。

### 颜色、圆角、阴影与焦点

- **主次按钮与链接形态**
  - 按钮类控件（`Button`、`Action`、`Menu`、`Popconfirm`、`Popover`、`ActionGroup`、`ToggleAction`）的变体与颜色：`Variant` 取 `Default`、`Filled`、`Light`、`Outline`、`Subtle`、`Transparent`、`White`，默认 `Filled`；`Color` 默认 `Primary`；两者互相独立，`Default` 变体下颜色不参与。什么都不写是主色实心按钮，中性按钮写 `.variant_default()`，单区最多一个主按钮。
  - 变体简写 `.variant_default()`、`.light()`、`.outline()`、`.subtle()`、`.transparent()`、`.white()`；`.primary()`、`.danger()`、`.warning()` 只设颜色。
  - `Link` 默认是文字链，悬停加下划线。调用 `.button()` 或变体方法后采用按钮规则。文字链也接受 `.icon(..)`，图标比正文小一档、与文字同行居中；配 `.icon_after()` 放在文字后面，如区块右上角的「查看全部」加 `icons::arrow_right()`。
  - 颜色为 `Color::Danger` 时才按危险操作处理。删除、清空、吊销等动作显式写 `.danger()`。菜单项是否移到危险分组按各自颜色判断，`Warning` 用橙色并保持声明顺序。

显式指定的变体和尺寸优先。没有指定时按容器选择默认值。`Default` 变体使用中性色，容器默认 `Default` 且动作颜色为 `Danger` 时改用红色 `Outline`。显式指定 `Default` 会保留中性色。

| 位置 | 按钮默认值 | 图标按钮默认值 |
| --- | --- | --- |
| 常规页面 | `Filled`、`Sm` | `Md` |
| 表格行内（`TABLE_ROW`） | `Subtle`、`CompactXs` | `Sm`，22px |
| 页头（`PAGE_HEADER`） | `Default`、`Sm`，主入口显式写 `Filled` | `InputSm`，36px |
| 批量操作条（`ACTION_BAR`） | `Default`、`CompactSm`，26px | `Lg`，34px |
| 表格工具栏（`TABLE_TOOLBAR`） | `Default`，跟随 `toolbar_size` | `InputSm` |

自定义容器通过 `ClosureCtx::at_position(PositionDefault::TABLE_ROW)` 等指定位置。`Popconfirm`、`Modal`、`Drawer`、`Popover` 和下拉面板通过 `without_position` 清除外层默认值。下拉菜单项不带按钮的变体类和尺寸属性。

| 表面 | 圆角 | 阴影 |
|---|---|---|
| 控件、Popover、Menu、Combobox、Notification、Tooltip | 默认 md 8 | 贴地无阴影。浮层 shadow-md。Notification shadow-lg |
| Card、Widget、列表卡片、查询区、表单 Section、Fieldset、折叠面板、Fly 详情纸面、Stat 指标卡 | md 8 | 无，只靠边框区分 |
| Modal | md 8 | shadow-xl |
| 会话过期弹窗 | md 8 | shadow-xl |
| Drawer | 0 | shadow-xl |

- 输入框、选择器和编辑器共用 `--kxed-control-border`，可编辑时悬停用 `--kxed-control-border-hover`。按钮外框用 `--kxed-border`，浮层外框与菜单分隔线用 `--kxed-popover-border`，卡片、分组和导航分隔线用 `--kxed-divider`。
- 输入框和选择器聚焦时只把边框换成 `--kxed-ring`，没有光晕。外框用 `:focus-within`，焦点移到下拉搜索框时触发器保留聚焦样式。
- 校验失败时只把边框换成 `--kxed-danger`，没有光晕。
- 非文本控件用 `--kxed-focus-outline`，偏移量取 `--kxed-focus-offset` 或防裁切的 `--kxed-focus-offset-inset`。

### 层级

叠放层级统一使用 `--kxed-z-*` token，自下而上依次为：`sticky`（吸顶）、`topbar`（Panel 顶栏）、`sidebar`（窄屏侧栏）、`overlay`（Modal 与 Drawer）、`dropdown`（窄屏的应用切换器与搜索框）、`tooltip`（热力图与独立账户页的说明）、`notification`（断线条与换页骨架）、`expired`（会话过期提示）。锚点浮层与通知显示期间在浏览器顶层，盖住以上全部，不用这些 token。

- **防裁切** 承载子 Schema 的容器（Modal、Drawer、Card、Collapse、RichText、直角 `Surface::Card` Infolist）不设 `overflow: hidden`。锚点浮层显示期间在浏览器顶层，不受祖先裁切。
- **不显示** 带 `hidden` 属性的元素一律不显示，组件与应用样式写的 `display` 都压不过它。浏览器端切换显隐时增删这个属性，或用 `x-show`。
- **叠放上下文** 局部上下文内可用 `0..=9` 加 `isolation: isolate` 排先后。吸顶容器内的 Modal 打开期间自动抬升至 `overlay` 层以盖住顶栏与表头。

### 动效

所有组件动画引用 [Livecell 主题 token](LIVECELL.md#主题-token) 定义的曲线与 class 对（进入取 ease-out、离开取 ease-in。系统开启减少动态效果时时长 token 自动归零，仅保留 2.4s 慢速旋转加载指示）。

| 交互 | 进入 | 离开 | 写法 |
|---|---|---|---|
| Modal | 面板与遮罩 mid ease 淡入，面板从上方 30px 滑下 | 同档反向 | `kxed-modal-enter`、`kxed-modal-leave` 与 `kxed-modal-hidden`（`transitionend` 后移除） |
| 会话过期提示 | 与 Modal 同档淡入，面板从 0.96 放大 | 不离开，出口是重新加载 | `@starting-style` |
| Drawer | 200ms ease 从所在边滑入，遮罩淡入 | 200ms ease 向同侧滑出 | `kxed-drawer-enter`、`kxed-drawer-leave` 与 `kxed-drawer-hidden` |
| Popover、Popconfirm、HoverCard、菜单、日期面板 | 150ms 淡入 | 150ms 淡出 | `kxed-motion-pop-*` |
| 下拉列表面板（选择器、自动补全、级联、树形选择、取色、时间、Mentions） | 无过渡，打开即出现 | 无过渡 | `x-show`（Mentions 用 `hidden`） |
| 窄屏侧栏 | 侧栏 mid 滑入，遮罩 mid 淡入 | 侧栏同档滑出，遮罩 mid 淡出 | 侧栏用 `panel.css` `translate` 过渡。遮罩用 `kxed-motion-fade-enter/leave` |
| Tooltip | fast 淡入，延时 `--kxed-delay-tooltip-open/close`（默认 0） | fast 淡出 | `kxed-motion-pop-*`，进出均为 fast |
| 通知 | 250ms 从右侧滑入（36rem 以下自上而下） | 250ms 整条滑回并淡出，同时收拢高度，下面的通知跟着补位 | 进入用 `@starting-style`，离开用 `kxed-notification-out` 与 `kxed-collapse`。morph 移除前写 `data-state="leaving"` 等 `animationend` |
| Alert 关闭 | - | mid ease-in 淡出并收拢高度 | `x-transition` 的 leave |
| Spoiler 展开与收起 | mid 从折叠高度展开到内容高度 | 同档收回折叠高度 | `max-height` 在 `--kxed-spoiler-max` 与 `max-content` 间配合 `interpolate-size: allow-keywords` 过渡 |
| Collapse、Section、JsonView、表格列设置与筛选面板 | mid 高度从 0 到 auto，箭头同步旋转 | 同档反向 | `::details-content` 加 `interpolate-size: allow-keywords` |
| Repeater 与 Builder 条目折叠 | mid ease-in-out 高度从 0 到 auto 并淡入 | 同档反向 | `x-show` 加 `kxed-item-body-enter/leave/hidden` |
| Tree 展开与收起 | 新子层 `kxed-slide` 纵向展开（mid ease-out-quint） | 子层 fast 反向收拢高度 | `tree` 扩展暂留收起子层并写 `data-state="leaving"` 与 `inert`，`animationend` 后移除 |
| Tabs | 面板 fast 淡入，选中页签的底线直接切换 | 旧面板直接隐藏 | `.kxed-tab-panel` |
| Button、ActionIcon、关闭键的 hover 与按下 | 无过渡，即时切换 | - | - |
| 按钮忙碌 | 超过 `--kxed-delay-busy` 后文字与图标 fast 变透明、宽度不变，正中的加载圈（Button 边长为按钮高度的 1/1.8，ActionIcon 为方块边长的 0.55，颜色取按钮文字色）150ms 从上方滑入淡入，叠一层 15% 明暗遮罩 | 文字立即恢复，加载圈 150ms 滑出 | runtime 写 `aria-busy`，见 [LIVECELL 委托属性](LIVECELL.md#alpine-csp-子集) |
| 表格刷新与页面导航 | 超过 `--kxed-delay-busy` 后遮罩 mid 淡入。导航显示顶栏进度条与骨架 | 立即消失 | `data-kxed-busy` 加 `transition-delay: var(--kxed-delay-busy)` |
| 新增与删除记录 | 新行 primary-light 底色 slow 淡回透明 | 删除行直接移除 | 新行带 `data-livecell-added` |
| 拖拽排序 | 被拖行透明度 0.5，落点画 2px 主色线 | drop 后立即消失 | `data-kxed-dragging` 与 `data-kxed-drop-position` |
| 页面导航转场 | 不做 | - | 保持页面切换直达高效 |

### 交互状态

所有可交互组件按适用性实现下表中的视觉样式与 ARIA 状态（纯图标按钮必带 `aria-label`。看图标就懂的控件不带 Tooltip，如全选框、列设置、行内「更多」、上下移、删除、图片替换、折叠、密码显示、主题切换与侧栏收起；图标含义不通用时才加）。

| 状态 | 规则 |
|---|---|
| hover | default 与 outline 用 `--kxed-default-hover`，行用同值，`--kxed-duration-fast` |
| active | 按钮、表格工具条的筛选与列设置 summary、LightFilter 触发器下移 1px，底色深一级。其余可点控件与条目行见尺寸表说明 |
| focus-visible | 见上文焦点规则 |
| disabled | 输入框类边框不变，换 `--kxed-disabled` 底色与 `--kxed-disabled-color` 字色，整体 opacity 0.6，`cursor: not-allowed`。勾选与开关另用 disabled 边框，不用透明度。按钮与图标按钮亮色没有边框，暗色下底色与卡片相同，用 `--kxed-disabled-border` 描边。分页键保留底色与描边，整体 opacity 0.4，暗色描边换 `--kxed-border-hover` |
| readonly | 输入框类外观与可编辑相同，只隐藏插入光标，仍可聚焦复制；要让锁定字段看得出来，改用 disabled。选择类控件渲染为 `disabled` 加 `data-kxed-readonly="true"`，未选中项换 `--kxed-readonly` 底色 |
| busy | `aria-busy` 加 `aria-disabled`（不设原生 `disabled`），往返超 `--kxed-delay-busy` 才显示忙碌态 |
| selected | primary-light 底加 light-color 文字。页签 2px 主色底线、字重 600。分页当前页是主色 filled。下拉选项另见下一行 |
| 下拉选项 | 已选中不换底色与字重，文字保持正文色：单选、自动补全、树形选择与级联末级在行尾画勾，多选在行首画复选框。悬停浅灰底（亮色 gray-0，暗色 dark-7），键盘当前项主色实心白字，级联已展开的上级是浅灰底（亮色 gray-1，暗色 dark-6）。适用于 `Select`、`Autocomplete`、`Cascader`、`TreeSelect`、表格筛选与分页条数下拉。`TagsInput` 的候选是浏览器原生 datalist，不受这组样式控制 |
| invalid | 外框、输入文字、placeholder 与前后缀换 `--kxed-danger`。未勾选 Checkbox/Radio/Switch 轨道换危险色边框。输入框下方错误文字比档位字号小 2px，挂 `aria-invalid` 与 `aria-describedby` |
| loading | 首屏用等尺寸 Skeleton。已有数据时叠局部遮罩加 `aria-busy`，保留旧数据不跳版 |
| empty、filtered-empty、error、forbidden | 分开渲染：没有记录给说明与引导动作，筛选为空给清除筛选，读取失败给重试，无权给返回路径 |

- **选择类只读**
  - `choice_control_attributes(ChoiceControlKind)` 输出 `disabled` 与 `data-kxed-readonly="true"`（见 [LIVECELL-COMPONENT 3.4](LIVECELL-COMPONENT.md#34-控件属性与-wrap)）。
  - `Cascader`/`TreeSelect`/`RichText` 挂 `aria-readonly`。

### 新组件检查清单

1. Rust 类型名沿用 SDUI 既有命名体系。
2. 工具条与行内控件接入 `Size` 并读取 `--kxed-control-height-*`。非输入控件使用尺寸表既有高度。
3. 间距只用 `--kxed-space-*`，字号与行高只用对应 token，字重只读 `--kxed-font-weight-regular/medium/bold`（400/600/700）。
4. 颜色只用语义 token（暗色由 `light-dark()` 自动派生），圆角、阴影按表面类型取值，层级只用 `--kxed-z-*`。
5. 补齐适用的交互状态样式与 ARIA 属性，禁用态不使用透明度。
6. 开合组件成对配置进出场动效 class 与 token，不新建 `@keyframes`。
7. 按需提供加载、空态、错误、无权限四态及对应下一步动作。
8. 前端表达式仅使用 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)，CSS 类名不与现有组件冲突。
9. 补充 Rust 渲染单测（属性、ARIA、`data-kxed-size`）与浏览器 e2e 用例（尺寸、明暗主题、窄屏无溢出、axe 无障碍通过）。

### CSS token 检查

`cargo xtask code-shape` 会扫描 `crates/livecell/web/src/`（不含 `tokens.css`、`tokens-components.css` 与 `motion.css`）及示例目录中的全部 CSS，命中以下任一字面量写法即报错（实现见 `css_tokens.rs` 与 `css_calc.rs`）。

- 十六进制颜色字面量。
- `height`、`min-height`、`max-height`、`block-size` 中的 `rem` 字面量。
- `margin`、`padding`、`gap`、`inset` 与方位偏移中的非零 `rem` 字面量（须用 `var(--kxed-space-*)` 或 `calc(-1 * var(--kxed-space-*))`）。
- 宽高属性中的非零 `em` 字面量（图标与键帽几何须读 `--kxed-icon-size-*` 或组件 token。`letter-spacing` 与 `text-underline-offset` 除外）。
- 宽度属性或自定义属性中小于 `4rem` 且不在阶梯上的 `rem` 值（小尺寸控件几何须抽为 `tokens-components.css` 组件 token）。
- `transform`、`translate`、`vertical-align` 中的非零 `rem`/`em`（须读 `--kxed-space-*`、`--kxed-chevron-nudge`、`--kxed-inline-icon-baseline` 等 token。百分比与 `1px` 按压位移除外）。
- `font-size` 中除自定义属性外的任何非零数值（须读 `--kxed-font-size-*` 或 `--kxed-rating-half-size` 等 token）。
- `transition`/`animation` 中的非零 `s`/`ms` 字面量、超出 `0..=9` 的数字 `z-index`，以及新增 `@keyframes`。
- 在 `calc`/`min`/`max`/`clamp` 中将无单位 token（`--kxed-line-height-*`、`--kxed-font-weight-*`、`--kxed-z-*`、`--kxed-motion-scale-*`）与长度值直接加减（长度运算须改读 `--kxed-line-box-*`）。
- `@media` 与 `@container` 里的 `min-width`、`max-width`、`<=`、`>`，以及 `36rem`、`48rem`、`62rem`、`75rem`、`88rem` 之外的宽度取值（只写 `(width < 36rem)` 与 `(width >= 36rem)` 这两种形式，实现见 `css_media.rs`）。

`crates/livecell/web/src/` 与 `crates/plugins/src/settings/fly/` 下的样式文件还要满足层叠分层的要求（实现见 `css_layers.rs`）。

- 第一行是 `@layer foundation, components, patterns, shell;`。
- 规则都写在 `foundation`、`components`、`patterns`、`shell` 四层之一里。必须留在层外的规则登记在 `css_layers.rs` 的 `UNLAYERED`，登记了却没用到也报错。

菜单另有一份名单（`crates/livecell/src/sdui/menu/contract.rs`），由它生成前端的 `contract.ts`。`menu.css` 里的菜单类名与 `data-kxed-size` 取值要在名单里，名单里的类名也都要有样式（实现见 `css_contract.rs`）。改名单后用 `contract.ts` 第一行的命令重新生成。

### Rust 里的前端代码检查

`cargo xtask code-shape` 还会检查 `crates/livecell/src/`、`crates/plugins/src/livecell/` 与 `crates/plugins/src/settings/fly/` 里的 Rust 源码，测试代码除外（实现见 `frontend_inline.rs`）。下面的写法会报错：

| 写法 | 改成 |
| --- | --- |
| 指令值里有赋值，或由 `format!`、变量、常量算出来 | 状态改写放进浏览器组件的方法。算出来的只读值与方法调用经 `Directive::directive` 写入，它在 debug 构建里拒绝赋值 |
| `x-data` 写对象字面量，`{}` 除外 | 状态放进浏览器组件，`x-data` 只写组件调用 |
| `style` 里有普通属性 | 固定外观写成类。随数据变化的值用 `--kxed-*` 自定义属性传给样式 |
| 内联 `<script>` 或 `on*=` 事件属性 | 脚本放进 `web/src/`，用 `script!(file:)` 引用。JSON 数据的 `<script>` 不受限 |

检查建立时已有的写法逐处列在 `frontend_inline.baseline`，条目只减不增。改掉一处就删掉对应的行，并调低 `frontend_inline_tests.rs` 里的 `CEILING`。应用自己调用的 `alpine(..)` 不受影响。

## 样式与资产

使用原生 CSS、语义类或 `style!` 声明样式。渲染视图时，框架按需收集 `Style` 和 `Script`。

内置样式都在 `@layer` 里，应用样式不要写 `@layer`：普通声明不论选择器权重和加载先后，都优先于内置样式。`!important` 相反，内置样式里的会压过应用的，见[升级指南](../../../docs/how-to/UPGRADING.md#内置样式进入层叠层)。

- **附加属性** 字段、只读条目、表格列与操作的 `extra_attribute`（含 `extra_input_attribute`、`extra_header_attribute`）写 `class` 与 `style` 时接在框架的值后面，跨列与列宽照常生效，同名 style 声明以调用方为准。其他属性名整值覆盖。自定义字段自己拼 `AttrBag` 时用 `AttrBagExt::base_style` 写框架声明。
- **按需样式与专属类**
  - `Slider`（`slider.css`）、`Repeater` 与 `KeyValue`（`collection.css`）等低频样式仅在渲染对应字段时下发。
  - `KeyValue` 行操作统一收入 `kxed-key-value-actions` 保持列数对齐，`FileUpload` 的删除键是 subtle 红色 ActionIcon。
  - 上传字段有三种入口。普通 `FileUpload` 默认是「选择文件」按钮加文件行。大文件、批量和导入场景声明 `FileUpload::dropzone()`，入口换成整块拖放区。`ImageUpload` 与 `FileUpload::image()` 一律是图片墙，`dropzone()` 与 `panel_layout` 对它无效。
  - 三种入口的整个字段控件都接拖放，入口旁的提示由 `accept`、`max_size`、`max_files`、`dimensions_hint` 与 `aspect_ratio` 生成。上传中显示进度。传输失败时保留文件行或图片方块，写出原因，可重试或移除。选中即被拒的文件不给重试。
  - 图片墙没有图时是一个虚线加号方块和提示。方块高 96px。声明 `aspect_ratio` 时宽度按比例算且图片裁切铺满，容器放不下时整块等比缩小。不声明时方块为 96×96，图片完整显示，`avatar()` 除外，它裁切铺满。
  - 单图字段有图后显示替换键（左右互换箭头）与删除键，换图成功前保留原图。多图字段的加号排在最后。多图建议同时声明 `keep_existing_files()`，只有追加模式下达到 `max_files` 后加号才消失。
  - 图片有访问地址时，点击在新标签页看大图。操作键在悬停或键盘聚焦时出现，触屏上常显。只读和禁用时没有加号、替换、删除与重排，`downloadable()` 的下载键保留。
  - 上传成功后图片墙立即用本地预览显示新图。`ImageUpload::without_local_preview()` 关闭本地预览。
  - Repeater、Builder、KeyValue 与 FileUpload 的条目按钮都是标准组件：上移、下移、复制、折叠、下载为 subtle 灰色 ActionIcon，删除为 subtle 红色 ActionIcon，档位比所在字段高一档（字段默认 sm 时为 md，字段 xl 时仍为 xl）；添加条目与添加块类型为 default 变体 Button，档位与所在字段相同（默认 sm）。可排序的 Repeater 行在操作组最前面另有 `.kxed-repeater-drag` 拖动手柄，它不是按钮。同一条目的操作键、Builder 的类型键与表格列设置里的移动键、固定方式键各自包在 `.kxed-button-group` 里：组内间距为 0，首尾只留外侧圆角，相邻描边拼成 1px；当前固定方式为 light 主色。表格工具条的「筛选」与「列设置」入口仍是 `<details>` 的 `<summary>`，带 `kxed-button` default sm 的 class，开合与键盘行为由 details 提供。「列设置」入口只显示图标，名称进 `aria-label`，不带悬停说明。

### 配色与对比度

配色以默认主题 tokens 的取值为准，kxed 不另设对比度下限。浏览器门禁 `browser-regression` 的 axe-core 检查 color-contrast 以外的 WCAG A/AA 规则（见[贡献指南的本地门禁](../../../CONTRIBUTING.md#本地门禁)）。

- **文字对比度** 主文字色 `--kxed-text` 在 `--kxed-body` 上，亮色 21:1（#000 在 #fff 上），暗色 9.37:1（#c9c9c9 在 #242424 上）。次要文字 `--kxed-muted`、占位符、禁用文字，以及状态色的实心、浅底与描边不保证 4.5:1。
- **文字色变量** `--kxed-<色>-text` 与 `--kxed-<语义>-text` 亮色取 6 档，暗色取 4 档。
- **边框与焦点** 控件边框取 `--kxed-control-border`，聚焦时边框取 `--kxed-ring`，禁用底色取 `--kxed-disabled`。Tooltip 使用反转语义变量 `--kxed-tooltip-bg` / `--kxed-tooltip-fg`。
- **实心底与前景字** 实心底亮色取 6 档、暗色取 8 档，所有颜色均配白字。
- **代码取色接口**
  - 文字 `color` 使用 `Color::text_var()`，SVG 描边、图表序列与开关轨道等图形元素使用 `Color::css_var()`。
  - `Color::custom(..).with_var(..)` 可通过 `with_text` 单独指定文字色变量。
  - `css_color` 白名单中的单值 hex 仅宜用于图标图形，状态文字统一使用语义色。
