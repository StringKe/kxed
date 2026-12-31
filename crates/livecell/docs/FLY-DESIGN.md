# Fly 后台页面规范

[Livecell](../README.md)

本规范适用于 Fly 默认页面、主题和[后台示例](../../../examples/full-admin/README.md)。单独使用 SDUI 时按[组件设计系统](SDUI-DESIGN.md)实现。

[导航](#panel-与导航)、[列表](#列表页)、[表单](#新建与编辑页)、[详情](#详情页)、[仪表盘](#仪表盘与工作台)、[自定义页](#自定义页面与直达配置页)、[配方](#页面配方)、[账户](#账户租户与管理设置)、[反馈](#动作反馈和状态)、[验收](#整页验收清单)

## 依据与分层

| 修改对象 | 实现位置 |
| --- | --- |
| 焦点、输入保护、连接恢复和页面更新 | [Livecell 运行时](LIVECELL.md) |
| 按钮、字段、表格和无障碍属性 | [SDUI](SDUI.md) |
| 导航、资源页、账户和租户切换 | [Fly](FLY.md) |
| 数据范围、授权、幂等和事务 | 业务服务。每次读写核对用户、租户与记录权限 |

## 全局视觉

样式用普通 CSS 和语义类名。颜色、焦点、圆角和阴影取自 [tokens.css](../web/src/foundation/tokens.css) 和 [color.css](../web/src/foundation/color.css)。`ADMIN_STYLE` 的作用域限于 `.kxed-fly`。灰底区块、表格行高与指标卡的后台样式是叠在基础组件上的一层，同样限于 `.kxed-fly`，文件与自定义方法见[后台外观层](SDUI-DESIGN.md#后台外观层)。

| 项目 | 默认值与用法 |
| --- | --- |
| 字体 | [Fly 默认样式](../web/src/shell/admin/admin.css)取 `lg` 作页标题、`sm` 作区块标题与正文、`xs` 作辅助文字。根字号 16px 时依次为 18、14、12px。Fly 正文行高 1.45，通用 SDUI 正文用 `md`、行高 1.55。字重 400、600、700 |
| 间距 | 关联项 4px，控件间 8px，同组区块 16px，页面区域间 24px |
| 颜色 | 蓝色用于主操作。成功、警告、错误、信息分别用绿、橙、红、青，配文字或图标。深浅色共用语义变量，`data-kxed-theme` 可指定主题 |
| 容器 | 默认圆角 `--kxed-radius` 引用 `--kxed-radius-md`（0.5rem）。浅色下页面底色取 `--kxed-canvas`（gray-0），列表页的表格、最外层 `Section` 与 `Tabs`、仪表盘部件和关联子表是[灰底区块](SDUI-LAYOUT.md#灰底区块)：标题带与分页条在灰底上，正文是白面板，三层底色深浅色下都分得开。卡片与查询区是白色纸面加 1px 边框，不加阴影。内层分组用分隔线或浅底。浮层用 md 阴影，模态框用 xl |
| 焦点 | 非文本控件用 2px 主色轮廓，偏移 2px，容器会裁切时改为内偏移。输入框用主题焦点边框 |
| 图标 | 同一套图标与尺寸。纯图标按钮有可访问名。看图标就懂的不加 Tooltip，含义不通用的才加 |
| 数量与金额 | 数字等宽、右对齐。`NumberColumn` 与 `NumberEntry` 共用货币格式。缺值显示「—」或指定占位符，保留真实的 0 |
| 时间 | 发生时刻输出 UTC，按用户时区显示。账期、营业日、截止日由应用按业务时区输出文本 |

## Panel 与导航

注册时用 `Panel::layout(Layout)` 选定布局。用户只能切换已开放的导航状态。

| 需求 | 选择 | 行为 |
| --- | --- | --- |
| 多级业务目录 | `Layout::side()`（默认） | 左侧固定导航，右侧自适应工作区 |
| 一级入口不超过 8 个 | `Layout::top()` | 一级导航横排。窄屏收进抽屉 |
| 一级分组和子目录 | `Layout::mix()` | 侧栏只显示当前分组的子项，没有子项时隐藏 |
| 给宽表让出空间 | `collapsed_sidebar()` | 默认收起侧栏。显示条目图标或标题首字，悬停与聚焦显示全名 |
| 长页随内容滚动 | `without_fixed_header()` | 取消固定顶栏 |
| 对照多份单据 | `tabs_bar()` | 保存地址。切换前处理未提交的表单 |
| 调整内容宽度 | `width(ContentWidth)` | 默认 `Wide`，`Full` 铺满，`Normal` 居中收窄 |
| 让分组始终展开 | `Panel::without_collapsible_groups()` | 分组标题没有折叠箭头，默认可折叠 |
| 跨应用办公 | [应用切换器与工作台](FLY.md#侧栏多应用切换器) | 至少两个可见入口才显示切换器。单独设置的工作台链接放在顶栏 |

- 菜单最多三层。导航、面包屑和标题使用相同名词，如「订单」。
- 顶栏高 56px，控件用 md。工具区放全局搜索、通知、账户、租户和帮助。新增、保存、导出留在页面内。
- 宽度小于 `48rem` 时导航收进抽屉，顶栏至多两行。`top` 和 `mix` 布局的面包屑移至内容区顶部。
- 面包屑只有一层时隐藏。显示时省略页头返回按钮。列表进入子页用 `return_to` 保存筛选、排序和分页。返回后恢复滚动位置。
- 从详情进入编辑，取消回详情，删除成功回列表。直接链接到无权限页面时按[授权结果](FLY.md#授权复核与超时收紧)处理。

## 页面模板

每页一个 `h1`。页头左侧放标题，右侧放主操作、次要操作和「更多」。页头的菜单按钮带向下箭头，行内的「更多」只显示主色的横向三点图标（名称只进可访问名，不带悬停说明）。危险操作放在菜单分隔线后。每组至多一个主按钮，导航链接用 `Link::button()`。页头与正文之间只留间距，不画分割线。

### 列表页

1. 页头放「新建」。在工具栏放筛选和刷新。列设置由表格按[默认隐藏列与列管理能力](SDUI-TABLES.md#工具栏和列)决定放不放。导出等页面动作可用 `.in_toolbar()` 移到表格上方。筛选条件改变后回第一页。详情页页签里的子表没有自己的页头行，新建和页面动作都在工具条。
2. 只有 `created_at` 列允许排序且页面没有指定其他排序时，才应用[默认创建时间倒序](FLY.md#全局默认值与默认排序)。多列排序用 Shift 加点击或 `Shift+Enter` 叠加，列头角标标明优先级。
3. 文本左对齐，数值右对齐，时间、状态和操作保持单行。主标识列用 `.record_title()`，兼作详情入口和窄屏卡片标题。次要列用 `.hidden_by_default()`，不允许用户收起的列用 `.always_visible()`。敏感字段须由服务端裁剪。
4. 行操作默认最多平铺两个，其余收进「更多」。[开关和选择列](SDUI-TABLES.md#动作驱动列与行内编辑)已绑定的动作默认从行尾移除。选中后才显示批量操作和数量，范围写明是本页，行内操作与单行写入的列控件（开关、勾选框、下拉、输入和 `ActionSelectColumn`）同时停用，执行时逐条复核权限。删除弹窗的选择与焦点见[二次确认](SDUI-LAYOUT.md#操作按钮的颜色与二次确认)。
5. 页码分页显示记录范围、实际总数和页码窗口。简单分页与游标分页显示范围、当前序号和上下页，不查询总数。游标模式下序号由链接递推，期间有增删时范围是估计值。按[取数要求](SDUI-TABLES.md#数据源和分页)选择模式。

### 新建与编辑页

- 表单默认[宽屏两列、窄屏一列](SDUI-FORMS.md#表单列数)，铺满内容区，与列表、详情同宽。长内容字段占整行，字段顺序要让同一行的两项相关，整张需要单列时写 `Schema::columns(1)`。少于 7 项不分组，7 到 15 项加小标题，超过两屏拆成 Section。线性长流程用 Wizard。
- 标签、必填标记、单位和格式在输入前可见。占位文字避免复述标签。密码设置 `autocomplete`，禁止回显和写入恢复快照。
- 少量互斥项用单选按钮，多选用选择器。设置页统一选择立即生效的开关或提交生效的复选框。
- 同名页签内用 `Section::without_heading()` 去掉重复标题。表单顶层直接放 `Tabs` 时，页签排在表单灰底的标题带位置，内嵌 `Section`、`Fieldset` 与 `LocalizedTabs` 自动降级；只有字段的表单，字段合在一张白面板里。依赖其他选项才出现的分组，用[表单条件](SDUI-FORMS.md)同时控制显示、校验和提交。
- 提交区靠右，取消在左，主按钮在最右，键盘顺序相同。字段错误显示在控件下，服务错误显示在提交区上方。
- 有两个及以上带标题的区块时，提交区是贴底的保存栏：通栏白底、高 64，内容不满一屏时也在底部。有未保存的修改时，按钮左边写「有未保存的修改」；服务错误是紧贴在栏上方的通栏提示条。键盘聚焦和报错定位的字段会停在栏的上方。
- 贴底的保存栏只在表单是页面最后一块内容时用。表单下面还有表格、关联列表、另一张表单或页尾，或旁边有侧栏时，服务错误与按钮并进这张表单最后一个区块的灰底，一眼看得出「保存」管哪张表单，也不会横在两块内容之间。
- 取消或返回不触发提交。有未保存修改时先确认，默认焦点和 Esc 都让用户留在当前页。只读页无需确认。

### 详情页

按 `Infolist` 声明分组，服务端按权限裁剪敏感字段。允许更新时，页头主操作为描边的「编辑」。资源支持删除且记录权限允许时，详情和编辑页头都提供删除，点击弹窗确认。删除始终放在「更多」末尾，只有这一项时也不平铺。可用 `ViewPage::without_delete()`、`EditPage::without_delete()` 分别关闭。

删除被业务拒绝（冲突、无权、输入不合格或结果未确认）时弹窗不关，原因写在弹窗里，列表、详情和编辑页都一样。系统故障和记录已不存在时弹窗关闭：列表和详情页弹通知，编辑页写在表单的错误提示里。

关联页保留父记录地址与权限，分别标明「删除记录」和「解除关联」。

### 仪表盘与工作台

核心指标、待办和常用入口优先。每张卡只表达一个主题。默认按最小宽度排布。要让宽屏固定三列，可将 `DashboardContract::columns()` 设为 `Some(3)`，单指标的 `StatWidget` 写 `column_span(1u8)`（默认占满整行），在平板和手机上核对两列和单列布局。指标注明范围、单位、分母和更新时间。趋势用时序图，对比用柱状图。进入明细时传递实际筛选条件。

[单卡加载失败](FLY.md#卡片状态映射与并发预算)时只在卡内重试。区分过期、无数据和真实零值。不要填模拟数据，使用者会把它当成真实读数。

### 自定义页面与直达配置页

非 CRUD 的直达配置页、分维度规则页与自由组合页通过 [`PageContract`](FLY.md#自定义页面) 组织，保持与资源页一致的视觉层级：

- **顶部维度切换**：多维度配置（如按市场或渠道）用无外框的 `PageTabs` 置于页头下方并同步 URL 查询参数；只有一个可用维度时调 `without_single_tab_bar()` 省略空页签栏。切换维度会协同表单未保存离开确认。
- **摘要与平铺表单**：顶部可放只读 `Infolist` 或 `Alert` 概览当前生效版本与范围。配置项按主题拆成平铺 `Section` 卡片（`FlyForm`），主保存键在提交区最右，无列表上下文时不放无意义的「取消」键；仅在检索、调试工具表单上显式关闭未保存离开确认。
- **页头动作与附属预览表**：页头动作沿用 3 键平铺上限、溢出「更多」与危险项分隔线；重置或立即刷新等操作走 `Popconfirm` 或 `Modal`。附属预览明细表（`FlyTable`）放表单下方，维度切换或动作执行后同步重载；需要自由拼装指标与图表时用 12 列 `PageGrid`，窄屏（390px）自动降为单列。

### 账户、租户与管理设置

登录和两步验证各用居中的单任务表单。资料、密码、TOTP、租户和会话独立提交。改密、启停 TOTP 和退出后终止当前会话，提示重新登录。

切换租户前显示当前与目标租户。完成后清空原租户的记录、选择和表单缓存。服务端重新校验成员资格。

### 结果页与异常页

流程结束时写明对象、动作与结果，提供至多两个后续操作。面板内记录缺失时保留外壳，提供返回列表的入口。首次打开就无权访问时，403 页不渲染受保护导航。账户登录用 `return_to` 返回原页，跨租户拒绝时引导切换租户。

## 页面配方

四类页面照下面的写法起步，默认行为不用声明。上一节给出页面结构规则，这里只写用哪些组件、默认得到什么、什么时候才自己写排布。代码是截取的函数，类型从 `kxed::plugins::livecell::{fly, sdui}` 引入，`EmbeddedRelation` 在 `fly::resource` 下。

### 配方一：列表页

组件是 `ResourceContract` 的 `table()` 与 `actions()`，下面两个函数写在应用的 `impl ResourceContract` 里。

| 要点 | 默认行为 |
| --- | --- |
| 筛选 | [`Bar` 排布](SDUI-TABLES.md#筛选器)：基础下拉选完即生效，`.advanced(..)` 进抽屉。窄屏只留搜索框和「筛选」键，全部筛选进抽屉，点「查询」生效 |
| 行内动作 | 平铺一两个，其余收进图标「更多」，危险项在分隔线后。名额与排序见[自定义动作](FLY.md#自定义动作) |
| 启停 | [开关列](SDUI-TABLES.md#动作驱动列与行内编辑)绑定动作，行尾不再重复放按钮 |
| 进详情 | [整行可点](SDUI-TABLES.md#行点击的写法)，主列是正文色的真实链接，`.record_title()` 指定主列；链接色只留给去别处的链接，行尾不放「查看」 |
| 批量 | 声明 `ActionScope::Bulk` 动作即有多选，文案「已选本页 N 项」，有选中时行内写入停用 |
| 页头 | 「新建」在前，导出与它并列。导出写 `ExportAction::make()` |

分页分三档。小表用默认的页码分页，显示总数。大表把 `ResourceContract::pagination_mode()` 设为 `Simple`，只给上一页、下一页，不做 `COUNT(*)`。只有几行的表放进自定义页，用 `FlyTable::without_pagination()` 关掉分页。

需要自己排布的情况：查大表要先攒齐条件再查时改 `FiltersLayout::Query`。参见[商品列表](../../../examples/full-admin/src/admin/products/mod.rs)和[逐行开关](../../../examples/full-admin/src/admin/quick_edit.rs)。

<!-- 不编译：截取的函数，省略 use，动作与列要接进应用自己的 ResourceContract -->
```rust,ignore
fn table(state: &TableState) -> Table {
    let status = SelectFilter::make("status")
        .label("状态")
        .options([FilterOption::new("open", "营业中")]);
    Table::make(state)
        .searchable()
        .filter_bar(FilterBar::new().basic(status).advanced(SelectFilter::make("city")))
        .column(TextColumn::make("name").label("名称").record_title())
        .column(
            ActionToggleColumn::make("enabled")
                .action("toggle_enabled")
                .confirm_off("确认停用？"),
        )
        .stacked_on_narrow()
}

fn actions(&self) -> Vec<ResourceAction> {
    vec![
        ExportAction::make(),
        ResourceAction::new("toggle_enabled", ActionScope::Record).toggle("enabled"),
        ResourceAction::new("close", ActionScope::Bulk)
            .configure(|action| action.label("批量停用").requires_confirmation()),
        ResourceAction::new("remove", ActionScope::Record)
            .configure(|action| action.label("清除").danger().requires_confirmation()),
    ]
}
```

### 配方二：详情页

组件是 `detail()`、`Infolist`、`Section` 与 `embedded_relations()`。页头最多占三个位置：放得下就平铺三个按钮，放不下或有删除时最多两个按钮加文字「更多」。每张详情卡片是一个占整行的 `Section`。[关联子表](FLY.md#关联-crud-页面)画在同一块灰底区块里：只有一张时标题带写关联名称，多张时标题带里是页签，新建与页面动作并进工具条。

需要自己排布的情况：页签里要混排摘要和多张子表时覆写 `view_content()`。参见[商品详情](../../../examples/full-admin/src/admin/products/mod.rs)。

<!-- 不编译：截取的函数，省略 use，子资源由应用实现 -->
```rust,ignore
fn detail(record: &Value) -> Schema {
    Schema::new()
        .component(Section::make("概览").child(
            Infolist::make(record.clone()).entry(TextEntry::make("name").label("名称")),
        ))
        .component(Section::make("结算").child(
            Infolist::make(record.clone()).entry(TextEntry::make("currency").label("币种")),
        ))
}

// 写在父资源的 `embedded_relations()` 里，`lines` 按父记录 ID 返回子资源。
fn relations<C: ResourceContract>(lines: fn(i64) -> C) -> Vec<EmbeddedRelation<i64>> {
    vec![EmbeddedRelation::new("lines", "明细", lines)]
}
```

### 配方三：表单页

组件是 `ResourceContract::form()`。[默认两列、窄屏一列](SDUI-FORMS.md#表单列数)，不写列数。长内容字段和区块自动占整行，整张要单列时写 `Schema::columns(1)`。

- 开关单独成组时放进 `Section`。
- 解释性说明写 `tooltip`，收进问号。输入前要看到的格式要求写 `helper_text`，留在字段下方。账户卡片是例外：密码长度要求与恢复码说明也收进问号。
- 长表单用 `Tabs` 分段。可增删的子行用 `Repeater`，默认可拖动排序。
- 可折叠区块里的字段报错时自动展开，有几个展开几个，焦点落在第一个出错字段。
- 整页表单最多一个带标题的区块时是一块[灰底区块](SDUI-LAYOUT.md#灰底区块)，底栏是最下面的一条，与表格的分页条同高，按钮靠右，右缘与字段对齐。两个及以上时每个区块各自成块，按钮在[贴底的保存栏](#新建与编辑页)里，右缘与区块对齐；表单不是页面最后一块内容时，按钮在最后一个区块底部，排法同单个区块。分步表单的底栏在它自己的白色纸面里，按钮靠左；弹窗与抽屉的按钮在浮层底部。

需要自己排布的情况：同一行的两项需要固定并排时用 `Grid`，前一步决定后一步时用 `Wizard`。参见[分页签表单](../../../examples/full-admin/src/admin/coupons.rs)和[子表下单页](../../../examples/full-admin/src/admin/place.rs)。

<!-- 不编译：截取的函数，省略 use -->
```rust,ignore
fn form() -> Schema {
    let basic = Schema::new()
        .component(TextInput::make("name").label("名称").required())
        .component(TextInput::make("code").label("编码").helper_text("大写字母与数字"))
        .component(Textarea::make("note").label("备注").tooltip("只在后台显示"))
        .component(Section::make("开放范围").child(Toggle::make("public").label("对外可见")));
    let lines = Schema::new().component(
        Repeater::make("lines")
            .label("明细")
            .schema(Schema::new().component(TextInput::make("sku"))),
    );
    Schema::new().component(Tabs::make("shop").tabs([
        Tab::make("基本信息").schema(basic),
        Tab::make("明细").schema(lines),
    ]))
}
```

### 配方四：设置与自定义页

组件是 [`PageContract`](FLY.md#自定义页面)、`Section`、`FlyForm`、`FlyTable` 与 `EmptyState`。整块功能的开关用 `Section::header_actions(..)` 放在区块标题行尾。几行的附属表用 `FlyTable::without_pagination()`。空状态写明原因和下一步动作：独立区块用 `EmptyState`，表格用 `empty_heading` 与 `empty_description`。

需要自己排布的情况：指标与图表自由拼装时用 `PageGrid`。参见[市场规则页](../../../examples/full-admin/src/admin/market_rules.rs)。

<!-- 不编译：截取的函数，省略 use，数据源由应用提供 -->
```rust,ignore
fn section() -> Section {
    Section::make("自动结算")
        .header_actions(Toggle::make("auto_settle").label("启用").hidden_label())
        .child(TextInput::make("hour").label("结算时刻"))
}

fn preview(source: SharedRecordSource) -> FlyTable {
    FlyTable::new("rates", source, |state| {
        Table::make(state).column(TextColumn::make("market").label("市场"))
    })
    .without_pagination()
    .empty_heading("还没有费率")
    .empty_description("先在上方填写默认费率并保存。")
}

fn empty() -> EmptyState {
    EmptyState::make()
        .description("还没有接入渠道。")
        .actions(Schema::new().component(Action::make("connect").label("接入渠道")))
}
```

### 不要做

- 侧边详情面板。看详情进详情页。
- 列表上方的视图页签或保存视图。
- 按状态分的预设页签。用状态下拉筛选。
- 给页面里的面加阴影。阴影只用于浮层，见[全局视觉](#全局视觉)。

## 动作、反馈和状态

| 状态 | 页面反应 |
| --- | --- |
| 首次为空 | 页签、工具条、表头与页头新建照常渲染，表体显示「还没有记录」的说明，不放第二个新建键 |
| 筛选无匹配 | 保留查询条件并提供清除入口 |
| 工作全部完成 | 显示完成状态 |
| 无权访问 | 面板权限撤销后清空业务内容。若仅内页事件被拒，默认保留页面，需要隐藏旧数据时配置 [`clear_on_forbidden_event`](FLY.md#授权复核与超时收紧) |
| 记录不存在 | 返回列表 |
| 加载失败 | 保留上下文，提供重试。隐藏 SQL、凭据和堆栈 |
| 加载或提交中 | 保持布局，标明忙碌，阻止重复提交 |
| 长任务 | 显示实际进度或阶段。服务端允许取消时才显示取消按钮 |
| 保存成功 | 页面结果明确时省略通知。简短提示默认 5 秒后自动消失，需处理的结果用 `persistent()` 保留 |
| 结果未确认 | 保留输入，提示先核对记录，再决定是否重试。补偿重放沿用原事件标识，避免重复写入 |
| 断线或身份失效 | 断线超过 1 秒显示重连提示。身份失效停止操作并引导登录 |

危险操作就近确认，初始焦点放在取消。标题用「删除这个订单？」或「执行这个操作？」。正文说明不可逆的后果。动态文案如「编辑{ $record }」，对象名前后不加空格。

## 交互质量

- 所有操作支持键盘。弹窗打开后锁定焦点，关闭时归还焦点。错误用 `aria-describedby` 关联字段，动态状态用 live region 播报。
- 过渡使用 `--kxed-duration-*` 和 `--kxed-ease-*`，遵循 `prefers-reduced-motion`。异步更新保持列宽、滚动位置和编辑中的输入。
- 按钮用明确动词。错误说明失败原因和恢复步骤，省去协议、库表与节点术语。

## 整页验收清单

在 1440px 和 390px 各测明暗两种主题。每项记录 `PASS` 或 `FAIL`，同时核对[页面结构](LIVECELL.md#整页开发期检查)。

| 编号 | 验收条件 |
| --- | --- |
| P1-P3 | 标题层级连续，字阶符合规范。各操作区最多一个主按钮。卡片不嵌套 |
| P4-P6 | 页头、字段、提交区左缘一致。同行控件等高，卡片间距和页面密度一致 |
| P7 | 无整页横向滚动，宽表在容器内滚动。抽屉可用按钮、遮罩和 Esc 关闭。触控目标至少为 `--kxed-control-height-md` |
| P8-P9 | 各状态可区分。删除需确认，提交有结果，重复点击被拦截 |
| P10-P13 | 返回恢复查询和分页。表单、表格及导航符合所选模板，切换标签不丢失未确认输入 |
| P14-P15 | 名称和格式一致。键盘可完成任务，明暗主题焦点清晰 |
| P16 | 控制台无异常、无意外请求失败 |

验证同一资源时，至少选一条可编辑记录和一条只读记录。先按标题进入详情，检查窄屏下链接、下拉框和删除确认不会互相触发。再调整排序、列显隐和分页，往返列表与详情，核对记录、范围和查询条件。最后收回权限，再从已打开页面发起操作，按[授权复核结果](FLY.md#授权复核与超时收紧)检查回执与残留内容。
