# kxed-livecell-sdui

`kxed-livecell-sdui` 是 Server-Driven UI (SDUI) framework 的 schema 层：`Schema` 声明契约、字段、布局、动作与 `ElementKind` 主题槽位。它依赖组件 runtime 层 `kxed-livecell`，不依赖 `kxed` facade 或 Fabric。

```toml
[dependencies]
kxed-livecell-sdui = "0.1"
```

本 crate 整体 re-export `kxed-livecell`，写完整页面只依赖它一个即可；只写自有 HTML 的应用可以只依赖 runtime 层。启用 `kxed` 的 `livecell-sdui` feature 时，同一套类型在 `kxed::plugins::livecell::sdui` 下可用。

`Schema` 保存未 render 的产品节点，`Closure<T>` 是字段、布局和动作共用的求值内核：静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和动作。

```rust,ignore
use kxed_livecell_sdui::{Schema, Section, TextInput};

Section::make("Profile").schema(Schema::new().component(TextInput::make("name").label("Name")))
TextInput::make("domain").label("Domain").prefix("https://").suffix(".com").helper_text("Public hostname").required().live()
TextInput::make("email").label(|ctx| format!("Email ({})", ctx.name())).value(|ctx| default_for(ctx.name()))
```

runtime 层的 `RenderContext` 不认识字段与布局类型。求值产品组件用本 crate 的扩展 trait `SchemaRender`：

```rust,ignore
use kxed_livecell_sdui::{RenderContext, SchemaRender, TextInput};

fn render(context: &RenderContext<'_>) -> kxed_livecell_sdui::Html {
    context.render(TextInput::make("name").label("Name"))
}
```

`ClosureCtx` 在求值时暴露当前字段的 `name()`、字符串 `state()`、`validation_error(field)`、`viewer()` 和 `operation()`；`get(path)` 读取 `LiveComponent::schema_state()` 的直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 的 `Direct`，因此 visible、required、label、format 与动作参数闭包可以基于跨字段状态、身份和本次 render 阶段求值，而不把业务状态放进 Alpine。

`ElementKind` 是主题槽位而不是字段类型：它是持有默认 class 串与「是否叠加输入基类」标记的 newtype，内置槽位是 `ElementKind::FIELD`、`ElementKind::TEXT_INPUT` 这类关联常量。`ElementKind::new(classes)` 声明容器与装饰槽位；`ElementKind::input_control(classes)` 声明输入控件槽位，`Field::new` 会先写入 `ElementKind::INPUT` 的 kxed-input 再写入槽位自身的 class。取值用 `default_classes()` 与 `has_input_base()`。

自定义字段是普通类型，不需要改本 crate：持有一个名为 `field` 的 `Field`，用上面两个构造函数声明自己的槽位，在 render 里用 `Field::bind` 拿到 `PreparedField`，把 `control_attributes()` 套到控件元素后交给 `wrap(control, chrome, extra_class)`，最后 `impl SchemaComponent` 接入 `Schema`。`kxed_livecell_sdui::schema::field_api` 的 `field_builders!` 一次生成与内置字段一致的链式 builder，同时实现 `AsField`；它包含校验（`field_validation_builders!`）、状态钩子（`field_state_builders!`）与排版（`field_layout_builders!`、`field_slot_builders!`）三组。只需要其中一组时用 `field_class_builders!`、`field_input_attribute_builders!`、`field_live_builders!`、`field_visibility_builders!`、`field_alpine_builders!`、`field_asset_builders!` 或 `component_asset_builders!`。框架没有字段注册表，扩展点只有 trait、公开类型与这几个宏。

```rust,ignore
use kxed_livecell_sdui::schema::field_api::field_builders;
use kxed_livecell_sdui::{ClosureCtx, ElementKind, Field, FieldChrome, Html, SchemaComponent};

const RATING_STAR: ElementKind = ElementKind::input_control("demo-rating-star");

impl SchemaComponent for Rating {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, selected) = self.field.bind(&self.value, context);
        prepared.wrap(stars(&prepared, &selected), FieldChrome::Group, None)
    }
}

field_builders!(Rating);
```

仓库中的 `examples/livecell-custom-field` 是完整可运行版本。

校验规则写在字段旁边。一条 `Rule` 同时映射成 HTML 约束属性、服务端判定与失败文案，两侧结论因此不会分叉。

```rust,ignore
use kxed_livecell_sdui::{Dehydrator, Rule, TextInput, TextTransform, Validator};

let email = TextInput::make("email").label("Email").rule(Rule::required()).rule(Rule::email()).live();
let slug = TextInput::make("slug").rule(Rule::alpha_dash()).trim().transform(TextTransform::Lowercase).live();

let valid = Validator::new().field(&email).field(&slug).report(&store, event_context);
let submitted = Dehydrator::new().field(&email).field(&slug).apply(&store);
```

内置规则 28 条，覆盖必填家族、长度、数值区间、格式、集合、跨字段比较与自定义判定。空值只触发 `required` 家族、`accepted`、`declined` 与 `custom`，可选字段留空不会误报格式错误。默认文案是简体中文并带 `:attribute` 占位，占位取 `validation_attribute`，缺省取 label，再缺省取字段名。`Rule::regex` 实现 HTML `pattern` 属性语义的整串匹配，不支持 lookaround、反向引用与 `\b`，遇到它们判不通过；pattern 512 字符、文本 4096 字符与 20 万步是三条 fail-closed 上限。

`Dehydrate` 与 `Dehydrator` 表达提交面：声明式管线（`trim`、`strip_characters`、`transform`）先跑，`dehydrate_state_using` 后跑。disabled 字段默认不带 `data-livecell-restore` 也不进提交面，需要保留时显式写 `.saved(true)`。`format_state_using` 与 `after_state_hydrated` 是水合钩子，无论值来自 field store 还是 `value(...)` 的 default 都生效。字段外壳另外提供 `tooltip`、`column_span[_sm|_md|_lg]`、`copyable`、`autofocus`、`hidden`、`mark_as_required` 与八个内容槽。

动作外观由 `ActionChrome` 一次给全，`Button`、`Link`、`Action` 与 `ActionGroup` 共用；`authorize` 求值为假时整个 action 不渲染。`DeleteAction`、`EditAction`、`ViewAction`、`CreateAction` 与 `ReplicateAction` 是配好 label、颜色与确认文案的构造函数。modal 表单字段写在 `$modal:<action key>` 命名空间下，两个 modal 用同名字段不共用状态，handler 用 `modal_field(key, field)` 读取。

字段 `.live()` 在 input 后 debounce 150 ms 更新服务端。`.live_with(LiveBinding::new().on_blur())` 失焦时立即更新；也支持 `on_focus()`、`on_change()`、`on_enter()` 和组合事件。`LiveBinding::input().throttle(300)` 在持续输入时按间隔发送最后的值。`.on(DomEvent::Blur, EventAction::new("validate").value())` 则独立调用业务动作，把字段当前值追加到参数；不要求 `.live()`。同事件的字段更新和动作合批，输入法组合输入与换页后的计时器由 runtime 处理。

`Table` 是列表组件。`TableState` 持有查询、上一次成功取回的一页记录与加载状态，`RecordSource` 是取数的唯一入口，`TableColumn` 决定每一列渲染成什么。搜索词、排序、页码、每页条数与筛选全部住在 URL 里：`from_location` 从 path 与 query 重建查询，`handle_event` 返回 `TableEvent::Reload` 时用 `sync_url` 把新查询写回地址，浏览器回退、粘贴链接与换进程重挂因此都落回同一页。

```rust,ignore
use kxed_livecell_sdui::{MemoryRecords, Table, TableEvent, TableQuery, TableState, TextColumn};

let table = TableState::new("users", std::sync::Arc::new(MemoryRecords::new(rows)))
    .with_defaults(TableQuery::new().with_per_page(25));

Table::make(&table)
    .column(TextColumn::make("name").sortable())
    .column(TextColumn::make("team.name").label("Team"))
    .searchable()
    .selectable()
```

每张表以表名为前缀独占 `<表>_search`、`<表>_sort`、`<表>_dir`、`<表>_page`、`<表>_cursor`、`<表>_per_page`、`<表>_f_<名>`、`<表>_s_<列>`、`<表>_group`、`<表>_group_dir` 与 `<表>_cols`，一页放多张表互不干扰。普通查询键等于 `with_defaults` 时不写进 URL，游标模式保留 `<表>_cursor=` 标识第一页。行选择是当前页 key 的数组，存在 field store 的 `$table.<表>.selected`，一次能选中的上限因此是 `MAX_PER_PAGE`（100）；查询一变选中集合当场失效，需要保留时写 `TableState::keep_selection_on_reload`。筛选器是 `TableFilter` 实现，内置 `SelectFilter`、`TernaryFilter`、`DateRangeFilter` 与 `CustomFilter`；汇总与分组由 `RecordPage::with_summaries` 和 `RecordGroup` 提供，渲染层只插行。`MemoryRecords` 是数据的一份进程本地副本，换进程重挂后查询会从 URL 重建，但原进程内发生过的写入不恢复；N>1 下的 `RecordSource` 必须读全集群可读的存储。列名是记录内的点分路径，第三方列持有一个 `Column` 并实现 `TableColumn` 即可与内置列混排。完整合同见 `docs/LIVECELL.md` 第 3.1 节。

`TableQuery::new().cursor_pagination()` 启用双向游标。数据源读取 `query.cursor()`，返回 `RecordPage::with_cursors(previous, next)`，导航仅显示上一页和下一页。`MemoryRecords` 内置支持，但要求每行有唯一标量键。搜索、筛选、排序、分组或每页条数变化会回到首个游标页。普通页码仍使用 `page`、`offset` 和可选总数；不支持游标的数据源收到游标查询时应拒绝，不能将它解释成偏移量。

`Infolist` 把一条记录写成 `<dl>` 只读详情，`Widgets` 把一组卡片铺成仪表盘栅格。两者不取数、不轮询：记录与数值由调用方在 `mount` 或 `event` 里取好后传进来，`render` 是同步的，刷新走用户动作或 realtime 推送。图表在服务端算好坐标渲染成 inline SVG，浏览器不参与绘制。

```rust,ignore
use kxed_livecell_sdui::{ChartKind, ChartSeries, ChartWidget, Color, Infolist, ListEntry, RepeatableEntry, Stat, StatWidget, TextEntry, Widgets};

Infolist::make(record.clone())
    .entry(TextEntry::make("customer.team.name").label("Team"))
    .entry(TextEntry::make("note").placeholder("no note"))
    .entry(ListEntry::make("tags").limit(3))
    .entry(RepeatableEntry::make("lines").entry(TextEntry::make("sku").inline()))

Widgets::new()
    .widget(StatWidget::make().heading("Summary").column_span(2u8).stat(Stat::make("Revenue", "$ 1380.00").color(Color::Success).chart(trend.to_vec())))
    .widget(ChartWidget::make(ChartKind::Line).labels(["D1", "D2", "D3"]).series(ChartSeries::new("Revenue", trend.to_vec())))
```

entry 的取值路径相对记录本身，缺失路径与 JSON `null` 落到 placeholder，`false` 与 `0` 仍然显示；`TextEntry::limit` 按 char 截断，`RepeatableEntry` 给对象数组的每一项嵌套一个子 `<dl>`。图表支持 `Bar`、`Line`、`Area`、`Doughnut`，没有有限取值时渲染 `empty_message` 而不是空 SVG，写进属性的坐标经 `svg_number` 夹成有限小数。entry 通用装饰由 `Entry` 一次给全：`tooltip`、`url`、`align`、`default`、`column_span[_sm|_md|_lg]`、`copyable`、`size`、`weight`、`color`、`icon`、`badge` 与八个内容槽；`BooleanEntry`、`UrlEntry`、`CodeEntry`、`KeyValuesEntry` 与 `Split` 补齐布尔、链接、代码、键值表与分栏。`TextEntry::trusted_html` 是唯一的 raw HTML 逃生口，调用方必须自己清洗。自定义 entry 持有一个 `Entry` 并实现 `InfolistEntry`，自定义 widget 持有一个 `WidgetChrome` 并实现 `Widget`，`entry_builders!`、`entry_common_builders!` 与 `widget_chrome_builders!` 生成与内置实现一致的链式 builder。完整合同见 `docs/LIVECELL.md` 第 3.2 节。

`RichText`、`CodeEditor` 与 `MarkdownEditor` 是三个编辑器字段，字段值都是纯字符串，走与其他字段相同的 field store、校验与提交面。浏览器库按字段挂载：Trix 与 Prism 的官方产物 vendor 在 `assets/vendor/`，由字段自己的 `script!(file:)` 随 `Html` 上浮，页面没用到就不下载，也不进 `runtime.js`。三条安全边界是：Trix 产出的 HTML 只写进 hidden input 的 `value` 属性，框架不提供把它当 trusted HTML 回写页面的方法，要展示富文本必须自己在 service 层清洗；Markdown 转换丢弃全部原始 HTML，链接与图片只放行 `http`、`https`、`mailto` 与相对路径；代码高亮是客户端行为，首屏 `<code>` 是转义后的纯文本，浏览器只写 `textContent`。

```rust,ignore
use kxed_livecell_sdui::{CodeEditor, CodeLanguage, MarkdownEditor, RichText, RichTextTool};

RichText::make("body").toolbar(&[RichTextTool::Bold, RichTextTool::Italic, RichTextTool::Link])
CodeEditor::make("config").language(CodeLanguage::Toml).line_numbers()
MarkdownEditor::make("readme").rows(16u16)
```

`Notification` 把标题、正文、图标、语义色、时长与动作编成一条消息，经 runtime 已有的通知通道下发，`notification_renderer()` 在浏览器侧解回来渲染。它不引入第二条通知协议：会话存储、每会话上限与跨页扇出全部沿用 runtime。

`PanelLayout` 是 admin 面板骨架，渲染 sidebar、topbar 与 content 三段，配 `Brand`、`ThemeSwitch`、`Breadcrumb`、`SubNavigation` 与五个 `Closure<Html>` 插槽。导航必须在 `mount` 里预先算好可见树：授权裁决是异步的而 `render` 是同步的，`Navigation::resolve(&access, &viewer, path).await` 交出 `ResolvedNavigation`，`render` 只读它。裁权入口是 `NavigationAccess`，与 engine 侧的 `NavigationAuthorizer` 应当接到同一个 authz 服务上。

`ResourcePage` 提供标题、页头与动作外壳，`FormState` 管理表单回填与重挂输入，`render_form` 接收应用提供的提交按钮与取消链接，`Dashboard` 提供 header、body、footer 三段 widget 栅格。它们不调用业务 service。`ResourceContract` 与四个 CRUD 页面由独立应用层 [`kxed-livecell-fly`](../fly/README.md) 提供。

`FormState::scoped(modal_scope(key))` 只捕获和提交对应 modal 的字段，校验错误保留完整命名域。普通表单不提交 `$table`、`$modal` 等框架状态。行内与批量动作的 modal 从页面 store 恢复输入，不从记录或页面的同名字段补值。`Table::row_action` 与 `bulk_action` 追加单个动作，复数形式 `row_actions` 与 `bulk_actions` 替换整组。browser 的 `message.completed` hook 带 `valid`，Modal 只在目标匹配且校验通过时关闭；应用可以向 `modal_scope(key)` 写入校验错误，显示整个动作的失败原因并保留弹窗。

`GlobalSearch`、`UserMenu`、`TenantSwitcher` 与 `SimplePage` 是账户域组件，`LoginForm`、`TotpChallenge`、`TotpSetup`、`TotpDisable` 是认证表单 Schema。认证是用户名加密码加可选 TOTP；RFC 6238 的计算属于 auth plugin，密码重置、邮箱验证、更换邮箱与邮件 MFA 不实现。多租户下框架只在路径授权这一层做隔离，数据隔离必须由使用者在每条查询与每次写入里自己表达，完整说明见 `docs/LIVECELL.md` 第 3.6 节。

字段值存储、morph、wire protocol、upload 和 browser runtime 属于 `kxed-livecell`。本 crate 提供基础组件与主题槽位；Fly 负责 Resource 应用逻辑。组件树不直接执行 SQL，业务写操作在 component event handler 中经应用 service 完成。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。

完整合同见仓库中的 `docs/LIVECELL.md`。

API 文档：https://docs.rs/kxed-livecell-sdui
