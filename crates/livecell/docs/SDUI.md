# SDUI 组件库

[Livecell](../README.md)

在 [Livecell](LIVECELL.md) 中声明表单、表格和页面。启用 [`sdui` 特性](../README.md#分层与-feature)，示例片段省略 `use kxed_livecell::sdui::*;`。可运行工程见 [livecell-foundation](../../../examples/livecell-foundation/README.md)。

| 要做什么 | 组件和示例 |
| --- | --- |
| 读写表单、绑定动作与校验 | [表单与动作](SDUI-FORMS.md) |
| 选择日期、编辑文本、编辑树形数据 | [字段与选择器](SDUI-FIELDS.md) |
| 排序、筛选、翻页与批量编辑 | [表格与批量操作](SDUI-TABLES.md) |
| 显示详情、趋势与分析结果 | [详情与图表](SDUI-CHARTS.md) |
| 组合卡片、列表和分步页面 | [数据展示与分页](SDUI-DISPLAY.md) |
| 导航、弹窗、提示与错误处理 | [导航与反馈](SDUI-LAYOUT.md) |
| 调整语言、颜色与控件尺寸 | [语言](#界面语言) · [设计系统](SDUI-DESIGN.md) · [样式与资产](#样式与资产) |
| 编写自有控件 | [组件扩展指南](LIVECELL-COMPONENT.md) |
| 让键盘与读屏可用 | [无障碍](SDUI-ACCESSIBILITY.md) |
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

`Timeline` 按时间展示记录，`JsonView` 展开树形数据，`Card` 组合图文和动作，`QrCode` 本地生成二维码 SVG，`PhonePreview` 在手机外框里嵌入预览页。[展示组件](SDUI-DISPLAY.md) · [手机预览](SDUI-DISPLAY.md#phonepreview)

### 分页

`Table` 与 `List` 已管理分页。自定义查询用 `Pagination` 与 `PaginationState`。[独立分页](SDUI-DISPLAY.md#分页)

### 折叠、页签与步骤

可展开的内容用 `Collapse`，并列内容用 `Tabs`。分步填写用 `Wizard`，只读进度用 `FlowSteps`。[可交互步骤](SDUI-DISPLAY.md#折叠页签与步骤)

## 布局与导航

`PanelLayout` 控制侧栏、顶栏和内容区。需要权限的导航项在 `mount` 中异步筛选。固定宽侧栏预览用 `Grid::sidebar`。[导航实现](SDUI-LAYOUT.md#布局与导航) · [固定宽侧栏](SDUI-LAYOUT.md#固定宽侧栏)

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

尺寸、配色、间距、层级、动效和交互状态在[设计系统](SDUI-DESIGN.md)。应用能赋值的 CSS 变量见[用变量调整组件](SDUI-DESIGN.md#用变量调整组件)。

## 样式与资产

使用原生 CSS、语义类或 `style!` 声明样式。渲染视图时，框架按需收集 `Style` 和 `Script`。

内置样式都在 `@layer` 里，应用样式不要写 `@layer`：普通声明不论选择器权重和加载先后，都优先于内置样式。`!important` 相反，内置样式里的会压过应用的，见[升级指南](../../../docs/how-to/UPGRADING-STYLES.md#内置样式进入层叠层)。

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
