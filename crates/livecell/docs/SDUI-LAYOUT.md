# SDUI 导航与反馈

[组件索引](SDUI.md) · [页面外观](#容器外观) · [导航](#布局与导航) · [反馈](#反馈) · [浮层](#浮层) · [菜单](#menu) · [页内目录](#anchor)

## 面板与导航

`PanelLayout` 组合侧栏、顶栏和内容区。注册后台路由与账户流程见 [Fly](FLY.md#panel)。

| 需求 | 选择 |
| --- | --- |
| 在页面内横排控件或垂直堆叠 | `Group` 或 `Stack`。按钮和输入框需要共用内侧边框时选 `FusedGroup` |
| 给字段分组并按条件显示 | `Section`，可配标题、说明、折叠状态和可见条件 |
| 固定展示待处理的问题 | [Alert](#反馈)，只有一段说明时用 `Alert::message` |
| 让用户确认或填写参数 | [Popconfirm、Modal 和 Drawer](#浮层)，按操作风险与输入量选择 |
| 导航项多、表格宽 | 见[面板布局](FLY-DESIGN.md#panel-与导航)和[跨应用入口](FLY.md#侧栏多应用切换器) |

### 页面文案与 Document

| 组件 / 类型 | 作用与核心配置 |
| --- | --- |
| `PageChrome` / `Document` | `PageChrome::capture` 采标题。`Document` 收 `main`、`sidebar`、`topbar`、`breadcrumb`（`DocumentError::DuplicateSlot`）与 `set_body_attribute` |
| `ThemeSwitch` | 顶栏按钮（`kxed-theme-switch-trigger`），切换 Light/Dark/Auto 并写 `THEME_ATTRIBUTE`（`data-kxed-theme`）与 `THEME_STORAGE_KEY`（`kxed-theme`），首屏由同步 `theme.js` 防闪白 |
| `ViewerProfile` | 宿主在 `mount` 调 `set_viewer_profile`、`render` 调 `with_viewer_profile` 注入（见 [FLY.md 的 Panel](FLY.md#panel)），子组件由 `viewer_profile()` 读取 |
| `UserMenu` | 共用 [Menu](#menu) 漫游（同名设 `key`）。`UserMenu::from_profile` 展示 `kxed-user-menu-avatar` 与角色副标题 |
| `TenantSwitcher` | `from_profile` 支持导航式（`path_template`/`url_using`/`external()`/`more(Link)`）与 POST 式 `submit_to(TenantSubmit::new(action, csrf))`（读 `csrf_token(&session)`） |

### 容器外观

`Section`、`Fieldset`、`Card`、`Collapse`、`Tabs` 与 `Infolist` 统一通过 `.surface(Surface)` 设置外框风格（输出 `data-kxed-surface`）。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn surfaces(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    let section = |title: &'static str, surface| {
        Section::make(title)
            .surface(surface)
            .schema(Schema::new().component(Placeholder::make("surface_note").content("区块内容")))
    };
    (
        ctx.render(section("卡片", Surface::Card)),
        ctx.render(section("填充", Surface::Filled)),
        ctx.render(section("朴素", Surface::Plain)),
    )
}
```

| `Surface` | 中文 | 外观 |
|---|---|---|
| `Card` | 卡片 | 分隔线色描边、md 圆角、`--kxed-surface` 底色与内边距，无阴影。Fly 后台里最外层的 `Section` 与 `Tabs` 画成[灰底区块](#灰底区块) |
| `Plain` | 无边框分组 | 没有描边、底色、阴影与外围内边距，标题与内容之间保留分组间距，相邻分组之间用细分隔线区分 |
| `Filled` | 浅底填充 | 没有描边，`--kxed-subtle` 浅底、md 圆角与内边距 |
| `Auto`（默认） | 自动 | 最外层按 `Card` 渲染，嵌在 `card`、`filled`、`separated`、`auto` 容器，或可编辑列表的条目、弹窗与抽屉正文、分步表单里按 `Plain` 渲染 |
| `Separated` | 分块 | 只用于 `Collapse`，每个面板单独成块；其他容器上没有描边与底色 |

#### 灰底区块

在 Fly 后台里，最外层的 `Section` 与 `Tabs`（`Auto` 或 `Card`）、独立的 `Table`、仪表盘部件和详情页的关联子表画成灰底区块：外框是 `--kxed-block-bg` 灰底、圆角 12，标题、页签条、工具条、页脚与分页条直接落在灰底上，正文是白面板。后台之外单独使用这些组件时，外观是上表的基础样式。颜色与尺寸在哪里改见[后台外观层](SDUI-DESIGN.md#后台外观层)。

- 灰底只有一层。区块里再放 `Table` 或 `Section` 时，里层不再画灰底；放进卡片、弹窗、抽屉、分步表单和可编辑列表的条目时也不画。
- `Section` 的正文全是子 `Section` 或部件（如 `ChartWidget`）时，每个各是一张白面板，之间隔 4px，详情页一组信息要分几块、[一个标题下并排几张图](SDUI-CHARTS.md#一个标题下并排几张图)时这样写。它们要直接放在正文里，或用 `Section::columns(n)` 排列；中间隔了 `Grid`、`Split` 时仍是同一张白面板。
- `Section` 或部件的正文只有一张表时，表格贴满白面板，不再加内边距。表格工具条只有动作或列设置时并进标题带右侧，不另占一行；表格有搜索、筛选或自己的标题，`Section` 可折叠、写了 `header_actions` 或 `header`，部件写了 `extra`，以及宽度在 36rem 以下时，工具条仍是单独一行。
- `Tabs` 的页签条占标题带的位置，每个面板是一张白面板。`compact()` 的页签和写了 `label` 的页签算一个字段，不画灰底。
- 整页表单（新建、编辑与设置页）按顶层带标题的区块数排：
  - 没有或只有一个时，整张表单是一块灰底，取消、保存所在的底栏是最下面的一条，没有底栏的只读表单底部只留 4px 灰边。只有字段时，全部字段合成一张白面板。分节外的字段直接落在灰底上，与分节里的字段同列；想让它们也在白面板里，就放进一个 `Section`。
  - 两个及以上时，每个区块各是一块灰底，间距 16，表单本身不铺灰底，底栏改为[贴底的保存栏](FLY-DESIGN.md#新建与编辑页)。表单下面还有内容或旁边有侧栏时，底栏并进最后一个区块的灰底。
  - 计数的是有标题的 `Section`、`Fieldset` 与非紧凑的 `Tabs`（页签条占标题带），直接放在表单里或隔一层 `Grid` 都算。`Repeater::section_items()` 不论有几个条目，都按两个及以上排。`without_heading()`、`Surface::Plain`、`Surface::Filled` 和嵌在别的区块里的不算。
  - `Wizard` 分步表单、弹窗与抽屉里的表单不画灰底，也没有贴底的保存栏。
- 单独的区块不要灰底时写 `.surface(Surface::Plain)`，仪表盘部件写 `.bare()`；一整块灰底的表单不随它去掉。

`Collapse` 的缺省是 `Plain`，另有 `Card`、`Filled` 与 `Separated`，外观见[折叠面板](SDUI-DISPLAY.md#折叠页签与步骤)。

`Section`、`Group`、`Stack`、`FusedGroup` 可由 `visible(condition)`、`hidden()` 或 `hidden_if(condition)` 控制整组内容。可见条件在服务端求值，依赖字段变化时要让字段回传。普通渲染和校验会跳过隐藏组。挂载时的[异步选项](SDUI-FIELDS.md#选择器字段)仍会预取，授权检查放在加载器内。

`Section::description(..)` 默认收进标题后的问号，悬停或聚焦时显示，图标与气泡和字段的 `tooltip` 相同。需要一直看得见的说明加 `.description_inline()`，写在标题下。没有标题的分节，说明始终写在标题下。可折叠分节的问号与折叠标题分开聚焦，点问号不开合；此时外层元素是 `<section>`，`<details>`（类名 `kxed-section-fold`）在它里面。

`Section::without_heading()` 不渲染 `<h2>`，页签内容区里与页签同名的分节用它去掉重复标题；`description` 也为空时整个 header 一并省掉。折叠的 `<summary>` 是点击目标，`collapsible()` 与 `collapsed()` 时忽略该设置。折叠状态键仍按标题生成。

`Section::icon(Icon::Activity)` 在标题前加一个装饰图标。`Section::header_actions(slot)` 把控件或动作放进标题带并靠行尾对齐，标题和问号留在行首，例如每种登录方式的启用开关。标题下有 `description_inline()` 的说明时，控件对着两行上下居中。控件与正文字段一样进绑定、校验与提交面，放多个时传元组。开关不显示文字时写 `.label(..).hidden_label()`，读屏仍能读到名称。折叠分节的 `<summary>` 里不能放可交互控件，控件改排在正文最前面并独占一行。详情页的记录动作不用放进这个槽，写 [`ResourceAction::in_detail_section`](FLY.md#列表动作列自动桥接与折叠布局)。表单里分节正文默认两列，规则见[表单列数](SDUI-FORMS.md#表单列数)。

`Section::heading_badge(Badge)` 在标题文字后放徽标，例如「共 3 条」或状态。`Badge::make` 与 `color` 都能接按记录计算的闭包，文字为空时不画。放不下时徽标随标题换行，读屏能读到；折叠分节与仪表盘部件的加载、失败状态同样显示，`without_heading()` 时不显示。`Section::heading_note(闭包)` 在徽标后放同一行的次要色短注，例如「12-31 13:05 检查」，显隐与换行规则相同。

`Section::body_visible_when(Condition)` 让正文按同页字段值在浏览器里当帧显隐，条件为假时分节只剩标题，条件写法见[本地联动](SDUI-FORMS.md#本地联动-visible_when)。条件同时传给正文与页脚里的字段：收起时不校验也不提交，要保留取值的字段加 `.saved(true)`。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn sms_provider() -> Section {
    Section::make("SMS code")
        .header_actions(Toggle::make("sms_enabled").label("Enable SMS code").hidden_label())
        .body_visible_when(Condition::field("sms_enabled").checked())
        .schema(Schema::new().component(TextInput::make("sms_name").required().saved(true)))
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Card, Fieldset, Schema, Section, Surface, TextInput};

fn profile_card() -> Card {
    Card::make().title("Profile").child(
        Section::make("Contact")
            .surface(Surface::Plain)
            .schema(Schema::new().component(TextInput::make("email"))),
    )
}

fn filled_group() -> Fieldset {
    Fieldset::make("Address").surface(Surface::Filled).compact()
}
```

- **自动去重** `Auto` 由 CSS 选择器在外层有框容器内自动降级为 `Plain`，避免卡片套卡片（显式嵌套两个 `Surface::Card` 会在开发期报错）。
- **一组字段的小标题** 区块或条目里写 `Fieldset::make("文案").compact().required()`：legend 带红星号，读屏随组名读出「必填」，组内字段标签显示为小号次要色。`required()` 只是标记，校验仍由字段各自声明。
- **组件差异** `Section` 与 `Fieldset` 支持 `compact()`。`Tabs` 的 `surface` 控制整体外框，`Tabs::card()` 只改页签头，两者互不影响。`Tabs` 另支持 `compact()`/`compact_if(...)` 收紧页签条与面板间距，以及 `contained()`/`contained_if(...)` 在嵌套场景下保留带浅底头部栏的独立卡片边界。`Infolist` 在 `Card`/`Filled` 下用 `density(TableDensity)` 调整疏密。

### 字段外壳与槽位排布

- **同行标签** 普通字段与 `Placeholder` 支持 `inline_label()` / `inline_label_if(...)`（输出 `kxed-field-inline-label`），宽容器下将标题列与控件列左右并排，窄屏折回上下堆叠。
- **八槽位同行布局** `field_slot_builders!()` 提供 `above_label`、`before_label`、`after_label`、`below_label`、`above_content`、`before_content`、`after_content`、`below_content` 八个插槽。其中 `before_label`/`after_label` 与标题同排包在 `.kxed-field-label-row`，`before_content`/`after_content` 与控件同排包在 `.kxed-field-content-row`。
- **布尔字段与展示/隐藏字段对齐** `FieldChrome::Boolean`（`Checkbox`、`Toggle`）会把字段级 `hint` 排在标题后。`Placeholder` 补齐 `AsField`、八个槽位及 `hidden_label(_if)` / `inline_label(_if)`；`Hidden` 补齐 `AsField`，与常规字段共用统一字段引用接口。

### 布局与导航

`PanelLayout` 提供包含侧栏、顶栏、多标签页栏与响应式内容区的应用骨架，主导航位置由 `navigation_mode(NavigationMode)`（输出 `data-kxed-layout`）决定。

| 取值 | 桌面 | 48rem 以下 |
| --- | --- | --- |
| `Side`（默认） | 侧栏放整棵导航，最底部是收起键。顶栏放面包屑与工具区 | 侧栏是抽屉，由顶栏的三线键（`Burger` sm 档）打开 |
| `Top` | 顶栏横跨整行放品牌位、横排导航与工具区，无侧栏。放不下的入口收进「更多」下拉 | 横排导航隐藏，三线键打开整棵导航抽屉。`fixed_sidebar` 与 `without_sidebar` 不生效 |
| `Mix` | 顶栏放一级入口，侧栏切换显示当前入口的子导航段，无子项时不出侧栏 | 一级入口换到顶栏第二行横向滚动，侧栏是抽屉 |

导航权限裁决是异步过程，必须在 `mount` 中调用 `Navigation::resolve` 预先生成可见导航树（公开无权限导航可用同步的 `resolve_public`）。

<!-- 不编译：`LiveComponent` 的 `mount` 方法体，引用所在组件的 `self.navigation`、`self.access` 与应用的 `navigation()` -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.navigation = navigation().resolve(&self.access, ctx.viewer(), ctx.path()).await?;
    Ok(())
}
```

| 组件 / 能力 | 关键配置与运行行为 |
| --- | --- |
| `PanelLayout` 外壳 | `width(ContentWidth)`。含 `topbar_start`/`end`、`sidebar_header`/`footer`、`header_action`、`without_fixed_header`、`fixed_sidebar`、`without_sidebar`。`without_topbar()` 去掉顶栏，`page_header(PageHeader)` 换页头 |
| `PageLayout` 外壳 | 官网、落地页这类不带后台导航的页面。用 `brand`、`header_start`/`center`/`end`、`heading`、`schema`、`footer` 组装，`narrow()` 与 `wide()` 控制内容宽度 |
| 应用之间跳转 | `app_launcher(url, label)` 在顶栏最左端放回到应用总入口的图标。`app_switcher(组件)` 放应用切换器，`Side` 布局在侧栏头部，`Top` 与 `Mix` 在顶栏左端并替代品牌位。Fly 后台改用 [`Panel::with_apps`](FLY.md#侧栏多应用切换器) |
| 侧栏折叠 | 桌面点侧栏底部的「收起侧边栏」，收起后只留图标，不带悬停说明。它排在 `sidebar_footer` 与启动器之后，不随菜单滚动。`fixed_sidebar()` 时不出现。展开 256px（Mix 布局 220px）、折叠 64px、顶栏 56px（`kxedSidebar` 写 `data-kxed-sidebar` 存 `SIDEBAR_STORAGE_KEY`/`sidebar_scope`，窄屏写 `data-kxed-drawer`） |
| 首字徽记与分组折叠 | 折叠态生成 `kxed-nav-initial` 与 `sdui-navigation-badge` 说明。`NavigationGroup::collapsible()`/`collapsed()` 由 `kxedNavGroup` 持久化 |
| `Brand` 与骨架 | `Brand` 含 `logo_image*`、`wordmark_image*`。`NavigationItem`/`Link::skeleton` 写 `data-kxed-skeleton`（`RouteSkeleton`），`Table::route_skeleton()` 按表格声明给出形状。启用 `fly` 特性时，`RouteSkeleton::form(&schema)` 与 `form_with_tabs(页签数, &schema)` 按表单声明给出形状 |
| `tabs_bar()` 多标签栏 | 由 `kxedTabsBar` 在 `TABS_STORAGE_KEY`（`kxed-tabs` 或 `tabs_bar_scope`）记录访问路径并切换（不保活实例）。已登录时记录按登录身份分开保存，key 为 `<data-kxed-tabs-key>:<viewer>`，读回地址时只接受同源的站内路径，首个导航项固定为不可关闭的首页，溢出显示横向滚动箭头 |
| `Navigation` 裁决 | `NavigationAccess`（并发 `NAVIGATION_CONCURRENCY` = 8，`navigation_access`/`AllowAllNavigation`）配 `authorize_with`（`data-kxed-active`/`trail`） |
| `NavigationBadge` | 支持同步计数，`dot()` 只显示状态点（文字留给读屏）。条目在顶栏下拉、混合布局的其他业务域或收起的分组里时，入口显示同色状态点。或调 `deferred()` 后通过 `navigation_badge_target`、`navigation_badge_html`、`navigation_badge_name_target`、`navigation_badge_name_html` 异步 morph 推送 |
| `Breadcrumb` / `SubNavigation` | `Breadcrumb::from_navigation` 自动提取路径（超 5 段折叠中间层至 Tooltip，`link_at` 可改写链接）。`SubNavigation` 在内容区顶部渲染二级页签导航。记录页要在面包屑显示上一级记录名时，实现 `LiveComponent::parent_label` |
| `GlobalSearch` | `GlobalSearchState`（`MAX_SEARCH_CHARS`、`DEFAULT_MIN_LENGTH`）调 `GlobalSearchSource::search`/`search_loader`（`SearchResult`），`kxedSearch` 响应 `⌘K` |
| `Group` / `Stack` | 把 `.schema(..)` 里的组件排成一行或一列，不带 chrome。`Group` 默认换行、竖向居中、靠起始端；`Stack` 默认子组件横向拉伸、靠顶端；两者间距默认 md（16px）。`gap(Size)` 取 `--kxed-spacing-*` 同名档（xs 10、sm 12、md 16、lg 20、xl 32），`justify(FlexJustify)`、`align(FlexAlign)` 改两条轴的对齐；`Group` 另有 `nowrap()` 与 `grow()`（子组件等分整行，每个不超过等分宽）、`title(text)`（悬停说明，输出 `title` 属性）与 `max_width("24rem")`（最大宽度，只放行数字加单位的 CSS 长度）。都支持 `column_span*`、`visible` / `hidden_if` |
| `FusedGroup` | 将一组相邻控件与按钮去除内侧圆角拼成一体，通过 `label(..)` 设置 `aria-label` |
| `Dashboard` | 分 header/body/footer 排布 widget，支持 `data(Value)`/`set_data` 与整页 `state(ViewState)`/`set_state`/`view_state()`/`status_view`（单卡状态见[只读详情与仪表盘](SDUI-CHARTS.md#只读详情与仪表盘)） |
| `ResourcePage` | 提供标题、页头动作、`status(impl SchemaComponent)` 与 `meta(text)`。`meta` 在页头右侧显示一条次要文字（例如更新时间），排在动作按钮左边，可多次调用，窄屏折到标题下方。将 `render_form(ctx, schema, submit, cancel)` 返回的视图传给 `page.render(ctx, body)` 可组成表单页（CRUD 约束见 [Fly](FLY.md)） |

### 固定宽侧栏

`Grid::sidebar(width_px, 组件)` 在栅格右侧加一列固定像素宽的侧栏，放预览、摘要一类内容，例如 [`PhonePreview`](SDUI-DISPLAY.md#phonepreview)。

- `Grid` 原有的列数和子项归主列，列数按主列宽度切换。
- 主列放不下 20rem 时，侧栏整列落到主列下面居中。容器比侧栏窄时侧栏跟着收窄。

## 反馈

反馈组件同步显示传入的状态。取数和轮询由宿主负责。

下面的示例渲染提示条、可关闭提示条、空态与输入骨架。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn feedback(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    (
        ctx.render(Alert::info("每小时自动部署一次。")),
        ctx.render(Alert::success("备份已完成。").closable()),
        ctx.render(
            EmptyState::make()
                .title("还没有发票")
                .description("第一笔订单完成后，发票会显示在这里。"),
        ),
        ctx.render(Skeleton::input()),
    )
}
```

### 选择反馈组件

一行说明用 `Alert::message(AlertKind::Info, "每小时自动部署一次。")`，只显示正文。需要标题和补充说明时用 `Alert::info("部署计划").description("每小时一次。")`。`closable()` 在浏览器保留已关闭状态，页面局部更新不会重新弹出。要跨会话记录「已读」时，用 `close_action` 回传并在服务端保存。

- **操作前** 纯文本说明统一用 `Tooltip`（仅 `<option>` 与 SVG `<title>` 用原生。自定义调 `ActionChrome::wrap_tooltip`、`PreparedColumn::wrap_cell_tooltip`）。含操作用 `Popover`，二次确认按风险等级选 `Popconfirm` 或 Modal 确认（见下）。
- **操作中** 命令在途用 `Spin` 或 `LoadingOverlay` 的 `while_loading(targets)`，首屏未就绪用 `Skeleton`，耗时超 2 秒的操作用 `Progress` 展示进度并提供取消入口。
- **操作后** 成功用自动消失的 `Notification::success`，字段报错走校验提示，区块失败用 `Alert`，后台任务失败用常驻的 `Notification::danger`，长流程终态汇总用 `ResultView`。

### 操作按钮的颜色与二次确认

操作按钮的颜色和二次确认的组件都代表操作的风险等级，按下表选，不按页面空间或习惯选。确认键与触发按钮同色。

| 风险等级 | 按钮颜色 | 确认组件 | 例子 |
| --- | --- | --- | --- |
| 不可恢复 | `Color::Danger` | Modal 确认（`Action::requires_confirmation` 加 `modal_*`） | 删除、强制删除、清除死信 |
| 可恢复的状态切换，或立即触发外部动作 | `Color::Warning` | 单条用 `Popconfirm`（`Popconfirm::make` 或 `ResourceAction::popconfirm`），批量或需要填内容用 Modal | 暂停与恢复、停用与启用、移出成员、重放、立即执行、从回收站恢复 |
| 普通确认 | `Color::Primary` | `Popconfirm` | 新建、保存、一般提交 |
| 查看类 | `Color::Gray` 的 default 或 subtle 变体 | 不确认 | 查看、编辑入口 |

- 删除一律用 Modal，不论能否从回收站恢复；批量动作一律用 Modal。
- 需要填内容的确认只能用 Modal，气泡不放表单字段。
- 不用 `Color::Success` 表示动作，成功绿只用于状态徽标与结果提示。

独立 SDUI 页面在布局骨架中放入 `OfflineNotice::make()` 可在断线超 1 秒时自动显示底部重连提示条（Fly Panel 已内置，见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)）。

<!-- 不编译：写在 `render` 方法体里，引用所在组件的 `layout` -->
```rust,ignore
use kxed_livecell::sdui::{OfflineNotice, Schema};

Schema::new().component(OfflineNotice::make()).component(layout)
```

内容区块可通过 `StatusView` 按 `ViewState` 统一分发加载、空态、报错、403 与 404 视图。

<!-- 不编译：写在 `render` 方法体里，引用所在组件的 `self.state`、`self.table` 与应用的 `orders_table` -->
```rust,ignore
use kxed_livecell::sdui::{Schema, StatusView, ViewState};

StatusView::make(self.state.clone()).content(Schema::new().component(orders_table(&self.table))).retry("reloadOrders")
```

| 组件 | 常用配置与行为细节 |
| --- | --- |
| `Alert` | 支持 `Success`、`Info`、`Warning`、`Error` 四类及 `description`、`actions`、`banner`、`icon`（默认不画图标）。`Alert::info(..)` 等写法的文字是标题（加粗、语义色）；只有一段说明时用 `Alert::message(AlertKind::Info, ..)`，不出标题行，正文常规字重、正文色。`closable()` 用局部状态隐藏，`close_action(name)` 额外通知服务端。`visible_when(Condition)` 按字段值显隐，见[本地联动](SDUI-FORMS.md#本地联动-visible_when) |
| `EmptyState` | 提供图标、标题、说明与 `actions` 引导下一步，`simple()` 切换紧凑形态 |
| `Skeleton` | 默认标题加三行段落，支持 `with_avatar`、`rows`（<= 12）、`round`、`without_animation`（默认带呼吸动画）、`size(Size)`、`loading(false)` 与自由组合块 `Skeleton::blocks` |
| `Progress` / `RingProgress` | `Progress` 支持线形、`Progress::circle` 与 `Progress::dashboard`（钳制 `0..=100`，满百默认 `Success`，支持 `steps(n)` 与多段 `section`）。`RingProgress` 渲染多段圆环与 `center` 内容（缺省环心留空）。两者缺省 `Size::Md` |
| `Spin` / `LoadingOverlay` | 服务端由 `Spin::spinning(bool)` / `LoadingOverlay::visible(bool)` 控制，客户端在途由 `while_loading(targets)` 控制。`Spin` 支持 `size`（默认 md）、`tip`（可见说明，默认不显示）与 `label`（读屏文案） |
| `ResultView` | `ResultStatus` 含 `Success`/`Error`/`Info`/`Warning`/`Forbidden`/`NotFound`/`ServerError`（带 `kxed-result-code`），支持 `extra`、`content`、`page_heading()` 与 `request_id()`（在副文本下显示 `Viewer::request_id()` 并带复制键；Fly 的 403、404 与读取失败结果页默认开启，编号为空时不显示） |
| `StatusView` | 将 `ViewState`（`Ready`/`Loading`/`Empty`/`Error`/`Forbidden`/`NotFound`，`result_status()` 转 `ResultStatus`）映射为对应视图，支持 `retry` 与 `retry_label` |
| `OfflineNotice` | 带 `OFFLINE_ATTRIBUTE`（`data-livecell-offline`），文案键 `sdui-offline`/`sdui-offline-detail`（应用用 `with_messages` 注册同名 key 即可覆盖，内置 `fly-*` 与 `sdui-*` 文案同理；`offline-notice.css`，固定在视口底部） |
| `Notification` | 调 `send` 或 `notify`（见[事件之外通知用户](LIVECELL.md#事件之外通知用户)），由 `notification_renderer()`/`NotificationTheme` 渲染 |

- **`Notification` 级别与存活** 含 `LEVEL_INFO`、`success`、`warning`、`danger`。`Notification::danger` 默认常驻，带动作的通知总是常驻，其余默认 5 秒后消失。`duration` 指定停留时间，短于 5 秒按 5 秒算，传零等于 `persistent()`。给 `danger` 通知设了时长，它也会自动消失。指针停在通知栈上时全部停表，键盘焦点只停所在的那一条，离开后按完整时长重新计。同屏上限 `DEFAULT_NOTIFICATION_LIMIT`（5 条，`NotificationTheme::limit(n)` 可改）。
- **通知位置** `NotificationPosition` 有 `TopStart`、`TopCenter`、`TopEnd`（默认）、`BottomStart`、`BottomCenter`、`BottomEnd` 六个取值，`Start` 与 `End` 跟随书写方向。整个应用改默认位置时用 `LivecellPlugin::with_notification_renderer(NotificationTheme::new().position(NotificationPosition::BottomEnd).renderer())`，只改一条时用 `Notification::position(..)`。窄屏铺满一行，只区分上下，同一边的不同位置同时有通知时会重叠。底部的通知遇到断线条或会话过期提示会上移。
- **通知无障碍与多节点** 关闭键读屏名取 `sdui-notification-close`（见[界面语言](SDUI.md#界面语言)）。多节点集群下经 relay 校验封印并扇出（见 [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出)）。

## 浮层

服务端预先渲染浮层，`Action` 的 Modal 例外：面板在打开后才取回（见[确认弹窗](SDUI-FORMS.md#确认弹窗)）。浏览器负责开合、焦点和键盘退出。锚点浮层与通知显示期间在浏览器顶层，不会被祖先裁切，按打开先后叠放。

- Alpine CSP 组件包括 `kxedDisclosure`、`kxedPicker`、`kxedDrawer`、`kxedHover`、`kxedMenu` 和 `kxedSubmenu`。选择器委托 `kxed:select-keys` 与 `kxed:calendar-keys` 处理键盘交互。
- 模态打开时背景停用，不能聚焦也不能点击，点遮罩仍能关闭。根元素同时变成 `overflow: hidden`，由弹窗上的 `data-kxed-open` 触发。
- 模态浮层（`Modal`、`Drawer`、高级筛选弹窗与抽屉、576px 以下的查询抽屉、窄屏主导航侧栏）打开时焦点落在 `[data-autofocus]` 元素，没有则落在第一个可见的可聚焦元素：是单选组时落在选中项，是可编辑区时落在可编辑区里。标题栏关闭键、问号说明、折叠标题与嵌入页（默认预设的富文本正文也是嵌入页）不作初始焦点，仍能用 Tab 到达；Tab 在浮层内首尾相接；Esc 在焦点于浮层内或已落到 `body` 时都关闭浮层，关闭后焦点回到触发键。
- 顶栏下拉（应用切换器、时区、用户菜单、主题）同一时间只开一个，后开的立即收起前一个，不播离场过渡。
- 样式见 `overlay.css` 和 `menu.css`，进出场动画见[动效表](SDUI-DESIGN.md#动效)。

`Tooltip` 在指针悬停或键盘聚焦时出现。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn tooltip(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Tooltip::make("悬停或用键盘聚焦时显示", Button::make("悬停我")),
    )
}
```

`Popconfirm` 是轻量的二次确认气泡。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
#[derive(Default)]
struct Reset {
    resets: u32,
}

impl LiveComponent for Reset {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "reset_cache" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.resets += 1;
        Notification::success("缓存已清除")
            .duration(Duration::from_millis(2_000))
            .send(ctx);
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        (
            ctx.render(Popconfirm::make("reset_cache").label("清除缓存")),
            view! { <p>{format!("已清除 {} 次", self.resets)}</p> },
        )
    }
}
```

`Drawer` 是从侧边滑入的表单面板。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn drawer(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Drawer::make("profile")
            .heading("编辑资料")
            .trigger("编辑资料")
            .schema(
                Schema::new()
                    .component(TextInput::make("drawer_name").label("姓名"))
                    .component(TextInput::make("drawer_email").label("邮箱")),
            ),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Button, Drawer, DrawerPlacement, Popconfirm, Schema, TextInput};
use serde_json::json;

fn order_overlays(id: u64) {
    Drawer::make("edit-order")
        .heading("Edit order")
        .placement(DrawerPlacement::End)
        .trigger("Edit")
        .live()
        .schema(Schema::new().component(TextInput::make("note")))
        .footer(Schema::new().component(Button::make("Save").action("saveOrder")))
        .close_after("saveOrder");

    Popconfirm::make("deleteOrder").label("Delete").key(format!("delete-{id}")).arguments([json!(id)]).title("Delete this order?");
}
```

| 组件 | 用途与常用配置 |
| --- | --- |
| `Drawer::make(key)` | `DrawerPlacement`、`OverlaySize`。存 `$drawer.<key>`（`DRAWER_FIELD_ROOT`/`drawer_field`），含 `live()`、`open_in`/`close_in`、`close_after`、`non_modal()` |
| `Popconfirm::make(action)` | 低风险操作就地 `alertdialog` 确认（选用见[操作按钮的颜色与二次确认](#操作按钮的颜色与二次确认)），动作参数仅挂在确认按钮上，同页重复时用 `key` 区分，仅在目标匹配且校验通过时收起 |
| `Popover` | 点击展开非模态 `role="dialog"` 面板，失焦、点击外部或按 Escape 收起 |
| `HoverCard::make(key, target)` | 悬停或聚焦展开预览卡，默认延时 `--kxed-delay-hover-open`/`close`（0 与 150 ms），可用 `open_delay`/`close_delay` 覆盖 |
| `Tooltip` | `Tooltip::make(text, component)` 或 `Tooltip::raw_html(text, html)`（亦供 `ActionChrome::tooltip` 复用，见[反馈](#反馈)）。非聚焦目标调 `focusable()`，重复出现设 `key` |
| `Affix` | 视口吸附容器（`kxed-affix-container`，偏移写 `--kxed-affix-offset`），支持 `StickyTop`、`StickyBottom`、`FixedStart`、`FixedEnd`（默认），固定模式在 `overlay` 层 |

- **滚动与焦点** 把选择器放进有横向滚动条的表格，或放进带滚动区的弹窗后，滚到边缘再打开。验证菜单、气泡与提示箭头仍指向触发器，按 Esc 后焦点回到触发器。
- **方位定位** `OverlayPlacement`（`Bottom`/`Top`/`Start`/`End`）写 `data-placement`，打开后由 runtime 放进浏览器顶层，用 Floating UI 定位成 `position: fixed`，空间不够时翻转或沿视口边平移。
- `Action` 的 Modal 打开时焦点落在第一个输入或按钮（标题栏关闭键与问号说明除外）；点遮罩默认关闭，表单值与本次打开时的快照不同就拦截并抖动提示（服务端回写确认改值后仍拦截，提交成功或取消后下次打开重新取快照），`close_on_backdrop_click()` 显式允许则不拦截，`without_close_on_backdrop_click()` 显式禁止。Escape 用同一份快照判断：有未保存的改动时拦截并抖动，没有时照常关闭，不受 `without_close_on_backdrop_click()` 影响。下拉与表格的搜索词、内层弹窗的开合不算改动，筛选面板不拦。侧滑抽屉形态仍默认不关含输入字段的表单。
- 确认气泡 `Popconfirm` 的按钮与 Modal 页脚同一档，面板有统一最小宽度（`--kxed-popconfirm-min-width`）；`width("20rem")` 指定面板宽度（只放行数字加单位的 CSS 长度），设置后不再受最小宽度约束。
- 通知栈默认在视口右上角、顶栏下方，没有顶栏的页面贴视口顶。它会短暂盖住页头右侧的操作键，通知之间的空隙可以点穿。改位置见[反馈](#反馈)的「通知位置」。
- **关闭控制** Drawer（事件由 `DrawerToggle::from_event` 解析）与 Modal 均支持 `without_close_on_escape`、`without_close_on_backdrop` 与 `without_close_button`。

### Menu

`Menu::make(label)` 渲染支持方向键漫游、快捷键提示、子菜单与行内二次确认的无障碍下拉菜单（`ActionGroup::overflow(n)` 与 `menu()` 底层同样复用它）。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn menu(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        Menu::make("更多")
            .key("demo-menu")
            .item(MenuItem::link(Link::make("文档", "/docs")))
            .item(MenuItem::link(Link::make("示例", "/examples"))),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Action, ActionGroup, Link, Menu, MenuItem, OverlayPlacement, Popconfirm};
use serde_json::json;

fn order_menus(id: u64, view: Action, edit: Action, duplicate: Action, delete: Action) {
    Menu::make("More")
        .key(format!("order-{id}"))
        .link(Link::make("Open invoice", format!("/orders/{id}/invoice")))
        .item(MenuItem::action(Action::make("duplicateOrder").label("Duplicate").arguments([json!(id)])).shortcut("Control+D"))
        .submenu("Move to", [MenuItem::action(Action::make("archiveOrder").label("Archive").arguments([json!(id)]))])
        .divider()
        .item(MenuItem::popconfirm(Popconfirm::make("deleteOrder").label("Delete").key(format!("delete-{id}")).arguments([json!(id)]).title("Delete this order?").placement(OverlayPlacement::Start)).danger());

    ActionGroup::make([view, edit, duplicate, delete]).label("More").key(format!("row-{id}")).overflow(2);
}
```

- **触发器与方位** 触发按钮复用 `ActionChrome`（或用 `trigger(html)` 自定义内容），`MenuPlacement` 支持 `BottomStart`、`BottomEnd`（默认）、`TopStart`、`TopEnd`，多行复用时设 `key`，`size(Size)` 同步控制触发器与菜单项档位。无任何可见菜单项时整组隐藏。
- **`MenuItem` 类型**
  - 支持 `action(Action)`、`link(Link)`、`popconfirm(Popconfirm)`、`group`、`divider()`、`submenu`。
  - 带确认的项点击后菜单立即收起：弹窗项由弹窗接管，关闭后焦点回到菜单按钮；`popconfirm` 项的菜单面板只隐藏自己，确认气泡固定在该项正下方（忽略 `Popconfirm::placement`），气泡经取消、Esc、点外部或动作完成关闭时菜单一并收起，Esc 只按一次。
  - 可加 `danger()` 与提示 `shortcut(text)`（按键由 `Action::keybinding` 注册）。
- **打开与焦点** 点击打开时焦点落在菜单面板上、没有任何项高亮，方向键进入首项或末项；键盘（上下方向键）打开时落在当前项（`aria-checked` 或 `aria-current` 为真），没有当前项落首项或末项。鼠标悬停与键盘焦点只在 `:focus-visible` 时才有底色，不会同时出现两处高亮。
- **键盘漫游** 由 `kxedMenu`、`kxedSubmenu` 与 `data-livecell-menu` 扩展处理方向键循环、首字母跳转、Home/End、右方向键展开子菜单与 Escape 归还焦点。

### Anchor

`Anchor::make(label)` 渲染页内目录导航（`<nav>`），结合 browser runtime 的 `data-livecell-anchor` 扩展通过 `IntersectionObserver` 高亮当前阅读章节并平滑滚动。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Anchor, AnchorLink, AnchorVariant};

fn toc() -> Anchor {
    Anchor::make("On this page")
        .offset(64)
        .sticky()
        .variant(AnchorVariant::Light)
        .active("intro")
        .link(AnchorLink::new("intro", "Introduction"))
        .link(AnchorLink::new("usage", "Usage").children([AnchorLink::new("install", "Install"), AnchorLink::new("configure", "Configure")]))
}
```

- **节点与配置**
  - `AnchorLink::new(id, title)` 支持 `child`/`children` 嵌套。
  - `Anchor` 支持 `direction(AnchorDirection)`（`horizontal()`）、`variant(AnchorVariant)`、`offset(px)`、`sticky()`、`active(id)` 与 `key`。默认 `AnchorVariant::Filled`，当前项填充主色。
