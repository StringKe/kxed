# SDUI 组件合同

`kxed-livecell-sdui` 是类似 Flux UI 的通用组件库，提供字段、布局、动作、表格、详情、仪表盘和页面外壳，可以脱离 Fly 使用。组件只消费 [Livecell runtime](LIVECELL.md) 的生命周期、HTML、字段存储和事件，不执行 SQL 或业务 service。SDUI 不持有 Resource、账户权限、租户流程或后台专用设计；这些由基于 SDUI 的 [Fly](FLY.md) 应用层组织。

依赖方式见 [SDUI README](../plugins/livecell/sdui/README.md)，自定义组件见 [扩展指南](LIVECELL-COMPONENT.md)。

## Schema 与求值

产品层按职责分为 `schema`、`fields`、`layouts` 和 `actions`。`Closure<T>` 属于 schema 求值内核，不属于某个字段；静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Schema` 保存产品节点而不是预先 render 的 HTML，`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和操作。产品组件组合 `HtmlXXXX`，不把 `.live()`、`.label()`、`.error()` 或 `.action()` 写进 HTML 层。

`LiveComponent::schema_state()` 提供当前 component 的结构化 schema 状态，默认是 `Value::Null`。runtime 层的 `RenderContext` 不认识字段与布局类型，求值产品组件的 `render(component)` 由 schema 层的扩展 trait `SchemaRender` 为它补上，作用域内 `use kxed_livecell_sdui::SchemaRender` 后按 `context.render(...)` 调用。求值时，`ClosureCtx` 同时暴露当前字段的 `name()`、字符串 `state()`、`validation_error(field)`、`viewer()` 和 `operation()`；`get(path)` 可读取 schema state 的直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 直接 render 的 `Direct`，因此 visible、required、label、format 和 action 参数闭包可以基于跨字段状态、身份和本次 render 阶段求值，而不把业务状态放进 Alpine。

```rust,ignore
use kxed_livecell::elements::{HtmlButton, HtmlH1, HtmlSection, ToHtml};
use kxed_livecell_sdui::TextInput;

HtmlSection::new()
    .attr("x-data", "{open:true}")
    .child(HtmlH1::new().child(Html::text("Page A")))
    .child(TextInput::make("name").required().live().render())
    .child(
        HtmlButton::new()
            .r#type("button")
            .data("livecell-click", "save")
            .child(Html::text("Save")),
    )
    .to_html()
```

产品 action 使用结构化 call，不把业务参数拼入 action 名称：

```rust,ignore
Button::make("Load view")
    .action("loadUserView")
    .arguments([
        serde_json::json!(142),
        serde_json::json!({"tableFilters": {"country": {"values": ["us", "ca"]}}}),
    ])
    .metadata(|ctx| serde_json::json!({"operation": format!("{:?}", ctx.operation())}))
```

需要确认或附加字段的操作使用同一 action call，只把开合留在 Alpine：

```rust,ignore
Action::make("deleteUser")
    .label("Delete")
    .arguments([serde_json::json!(142)])
    .modal(
        Modal::make("Delete user")
            .description("This cannot be undone")
            .schema(Schema::new().component(TextInput::make("reason").live())),
    )
```

`Action` 没有 modal 时直接 render 为结构化 call。modal 表单字段写在 `$modal:<action key>` 命名空间下，两个 modal 用同名字段不共用状态，handler 用 `modal_field(key, field)` 读取。面板带 `role="dialog"`、`aria-modal`、`aria-labelledby`、可选 `aria-describedby`、右上角带 `aria-label` 的关闭按钮，以及首尾相接的焦点陷阱；Escape、取消、关闭与 backdrop 都把焦点还给触发按钮。modal 的 open/close 是 Alpine local state，字段仍是 server state；只有匹配该 action 的 `message.completed` hook（browser runtime 同时以 `kxed:message.completed` window event 派发）才关闭默认 modal，失败和 validation 不会被浏览器伪装成成功。默认 Modal 只是可替换产品 UI，第三方仍可用 hook、directive 和 `HtmlXXXX` 实现自己的 overlay。

action 外观由 `ActionChrome` 一次给全：label 与 `hidden_label`、`visible`、`authorize`、`icon` 与 `icon_position`、`tooltip`、`badge` 与 `badge_color`、`keybindings`、`color`、`size`、`variant`、`disabled`、附加 class 与属性、Alpine 指令与 assets。`Button`、`Link`、`Action` 与 `ActionGroup` 都持有它，因此外观与授权只有一套实现；`authorize` 求值为假时整个 action 不渲染，不是渲染成禁用。`ActionGroup` 把一组 action 收进下拉面板或并排渲染；下拉面板是 disclosure，不声明 menu 语义，组内按钮按 Tab 顺序可达，Escape 关闭面板并把焦点还给触发按钮。`DeleteAction`、`EditAction`、`ViewAction`、`CreateAction`、`ReplicateAction` 是配好 label、颜色与确认文案的构造函数，不绑定任何持久化语义。

`arguments(...)` 接静态 `Value` 序列，`arguments_with(...)` 接 `Closure<Vec<Value>>`，`metadata(...)` 接 `Closure<Value>`，其中 metadata 只有求值为非空 JSON object 时才输出。Button render 为经过 attribute escape 的 `data-livecell-params` 和 `data-livecell-metadata`；browser 委托层解析后写入 `calls[].params/metadata`。handler 以 `ComponentOperation::Call { params, metadata }` 读取规范结构，事件参数始终视为不可信输入。

`HtmlXXXX` 只建模 tag、全局属性、已实际使用的元素专用属性和子节点。`TextInput`、`Textarea`、`Select`、`Checkbox`、`Radio`、`Toggle`、`Button` 和 `Link` 才拥有字段外壳、默认语义 class 与 Livecell binding。`html!` 继续作为手写 markup 入口，`HtmlXXXX` 不替代它，也不构成新的语言级 DSL。

`ElementKind` 是主题槽位而不是字段类型，也不参与分派：它是一个 newtype，持有一串默认 CSS class 和「是否叠加输入基类」的标记。内置槽位是 `ElementKind::FIELD`、`ElementKind::TEXT_INPUT` 这类关联常量。应用与第三方 crate 用 `ElementKind::new(classes)` 声明容器与装饰槽位，用 `ElementKind::input_control(classes)` 声明输入控件槽位；后者让 `Field::new` 先写入 `ElementKind::INPUT` 的 kxed-input 再写入槽位自身的 class，因此自定义控件与内置 `TEXT_INPUT` 共用同一套输入外观。槽位取值用 `default_classes()` 和 `has_input_base()`。新增槽位不改 schema 层源码，主题只需为新 class 补样式。

自定义字段是普通 Rust 类型，schema 层没有字段注册表。类型持有一个名为 `field` 的 `Field`，在构造函数里用 `Field::new(name, kind)` 拿到全部通用 chrome 状态；render 时用 `Field::bind`、`Field::bind_bool` 或 `Field::prepare` 得到 `PreparedField`，把 `control_attributes()` 套到真实控件元素上，再交给 `PreparedField::wrap(control, chrome, extra_class)` 补上 wrapper、label、hint、helper、error 与 assets。`kxed_livecell_sdui::schema::field_api::field_builders!(MyField)` 一次生成与内置字段一致的链式 builder，覆盖 label、helper_text、hint、error、required、disabled、readonly、placeholder、prefix/suffix、live、debounce、visible、inline、alpine、class、extra_attribute、style、script、sensitive，以及校验（`rule`、`rules`、`validation_attribute`、`validation_message`、`mark_as_required`）、状态钩子（`format_state_using`、`after_state_hydrated`、`dehydrate_state_using`、`saved`、`trim`、`strip_characters`、`transform`）与排版（`autofocus`、`hidden`、`tooltip`、`column_span[_sm|_md|_lg]`、`copyable`、八个内容槽）；只需要其中一组时用 `field_class_builders!`、`field_input_attribute_builders!`、`field_live_builders!`、`field_visibility_builders!`、`field_alpine_builders!` 或 `field_asset_builders!`，不持有 `Field` 的布局与动作组件用 `component_asset_builders!(assets)`。最后 `impl SchemaComponent for MyField` 让它直接进入 `Schema`、`Section`、`Grid`、`Tabs` 和 `Repeater`，与内置字段同层组合。

```rust,ignore
const RATING_STAR: ElementKind = ElementKind::input_control("demo-rating-star");

impl SchemaComponent for Rating {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, selected) = self.field.bind(&self.value, context);
        prepared.wrap(stars(&prepared, &selected), FieldChrome::Group, None)
    }
}

field_builders!(Rating);
```

`examples/livecell-custom-field` 是这条扩展路径的可运行证据：`Rating` 星级评分字段完全定义在 example crate 内，只依赖 facade 的 `livecell-sdui` feature，声明 `demo-rating` 与 `demo-rating-star` 两个自有槽位并附带自己的 CSS 文件，与内置 `TextInput` 一起放进同一个 `Section`。

## 字段事件

字段通过 `LiveBinding` 声明更新时机，通过 `EventAction` 声明业务动作：

```rust,ignore
TextInput::make("name").required().live()
TextInput::make("query").live_with(LiveBinding::new().on_change().on_blur().on_focus().debounce(200))
TextInput::make("search").live_with(LiveBinding::input().throttle(300))
TextInput::make("title").live_with(LiveBinding::new().on_blur())
TextInput::make("code").live_with(LiveBinding::new().on_enter())
TextInput::make("lookup")
    .on(DomEvent::Focus, EventAction::new("opened"))
    .on(DomEvent::Blur, EventAction::new("validate").value())
    .on(DomEvent::KeyDown, EventAction::new("search").key("Enter").value().prevent_default())
TextInput::make("email")
    .label(|ctx| format!("Email ({})", ctx.name()))
    .placeholder(|ctx| format!("Enter {}", ctx.name()))
    .value(|ctx| default_for(ctx.name()))
    .required_if(|ctx| ctx.state().unwrap_or_default().is_empty())
```

`live()` 是 input 触发的服务端字段更新，默认 debounce 为 150 ms。`live_with` 可组合 input、change、focus、blur 与 Enter；没有 input 时默认立即更新，也可显式设置 debounce。`throttle(ms)` 首次立即发送，在间隔内保留最后一次值，到期发送；持续输入不会无限延后。debounce 与 throttle 互斥，最后设置的策略生效。中文输入法组合期间不发送中间 input，也不响应确认候选词的 Enter；组合结束后发送最终输入。事件只读取绑定控件自身，不把子控件的冒泡输入解释为父模型值。

`on(DomEvent, EventAction)` 独立绑定原生事件动作，适用于 HTML 元素、`HtmlAttributes` 和 SDUI 字段。支持 click、dblclick、submit、input、change、focus、blur、keydown 与 keyup。`arguments`、`metadata` 保留结构化数据，`value()` 把触发控件当前值追加到参数尾部，checkbox 与多选保留 bool 或数组。`key("Enter")` 按 `KeyboardEvent.key` 精确匹配，`self_only()` 排除子元素事件，`prevent_default()` 阻止浏览器默认行为；click 与 submit 动作自动阻止默认跳转或提交。参数按 JSON 解析，不执行表达式。

同一次事件同时命中字段绑定和动作时，字段更新与动作在一个请求中发送，使用动作的 debounce/throttle。其他待发送字段值在动作调用前一起取当前 DOM 值；显式 `$set` 暂存按既有规则合入。离开页面、runtime 清理或元素脱离 DOM 后，待发送计时器不能把旧值带到新页面。业务 handler 仍必须验证参数和权限。

此 API 对齐 Livewire 的常见交互语义，不解析 `wire:*` 属性或 PHP 表达式。Livewire 4.x 的普通 `wire:model` 默认延迟到动作提交，`.blur`、`.change`、`.enter` 与 `.live` 可组合；这里的 `LiveBinding` 专门声明服务端更新，本地联动使用 `$get`/`$set`。对应交互定义见官方文档：[wire:model](https://livewire.laravel.com/docs/4.x/wire-model)、[actions](https://livewire.laravel.com/docs/4.x/actions)。

底座同时支持：

1. 配置链；
2. 全部取值方法上的 `Closure<T>`（静态量或 `Fn(&ClosureCtx<'_>) -> T`）；
3. 自定义 component 或整页 component。

## 表格

`Table` 是 schema 层的列表组件，把一页记录写成 `<table>`。它由三部分组成：`TableState` 持有查询、上一次成功取回的一页记录与加载状态；`RecordSource` 是取数的唯一入口；`TableColumn` 决定每一列渲染成什么。取数只发生在 `mount` 与 `event`，`render` 是同步的，只把已经取回的记录写成 HTML。

窄屏表格在独立区域内横向滚动，保留列关系和完整操作标签。该区域可用键盘聚焦；表格的 `caption` 同时作为区域的可访问名称，应用应提供能区分多张表的标题。弹窗只在打开时处理全局关闭事件，关闭后焦点返回对应触发按钮。

表格状态是上一段状态归属规则的直接应用：搜索词、排序、页码、每页条数与筛选全部进 URL，`TableState` 不从进程内存恢复任何一维。三条入口都接同一份状态。

```rust,ignore
fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
    let path = context.path().to_string();
    let query = context.query().map(str::to_string);
    self.table.from_location(&path, query.as_deref());
    Box::pin(async move {
        self.table.load().await;
        Ok(())
    })
}

fn event<'a>(&'a mut self, event: ComponentEvent, context: &'a mut EventContext<'_>) -> ComponentFuture<'a> {
    Box::pin(async move {
        if self.table.handle(&event, context).await == TableEvent::Reload {
            self.table.sync_url(context);
        }
        Ok(())
    })
}
```

浏览器只能驱动表格声明过的查询维度。`Table::capabilities()` 从表格声明收集 `TableCapabilities`：`sortable` 列的排序键、`searchable` 列的单列搜索键、已登记 `TableFilter` 的筛选键、`group` 下拉的分组列，以及工具条 `searchable()` 打开的全局搜索。构造状态时把它交给 `TableState::declare`，必须在 `from_location` 之前：

```rust,ignore
fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name").sortable().searchable())
        .filter(SelectFilter::make("role"))
        .searchable()
}

let table = TableState::new("users", source);
let capabilities = users_table(&table).capabilities();
let table = table.declare(capabilities);
```

没有声明的键不报错，也不回显。`TableUrl::decode` 跳过未声明的 `<表>_sort`、`<表>_group`、`<表>_f_<名>`、`<表>_s_<列>` 与未开放的 `<表>_search`，查询保持 `with_defaults` 的值；wire 上的同类事件返回 `Unchanged`，查询不变，`sync_url` 也不会把这些键写回地址。默认排序列与默认分组列可以翻转方向，因为它们的顺序本来就可见。不经 `TableFilter` 注册的自定义筛选控件要用 `TableCapabilities::filters` 补上键，再 `merge` 进表格声明。不调用 `declare` 时浏览器只能翻页、改每页条数和切换列显隐。

`TableState::load` 交给数据源的查询带着 `TableQuery::capabilities()`，其中包含声明与 `with_defaults` 里的服务端维度。自定义 `RecordSource` 可以据此再做一次白名单检查。`capabilities()` 为 `None` 表示查询完全由服务端代码构造，没有经过 URL 或 wire。

`TableState::apply_event` 按表名精确匹配后返回三态：`Ignored` 表示目标不属于本表，调用方必须原样放行给其他组件；`Unchanged` 表示已应用但查询没变；`Reload` 表示查询变了。`handle_event` 在 `Reload` 时顺带取数；组件的 `event` 用 `handle`，它在 `handle_event` 之外把应用时解析出的整页选择写回 field store。`sync_url` 走 `EventContext::navigate`：新地址上重新 mount 一次，旧 page 随即释放，因此浏览器回退、粘贴链接与换进程重挂都落回同一页。一页放多张表时，`users` 的翻页不会落到 `users_archive` 上。

数据源只有「按查询取一页记录」一个语义，没有查询构造器、关系或迁移概念，SQL、HTTP、缓存与内存集合都能实现它：

```rust,ignore
impl RecordSource for Users {
    fn load<'a>(&'a self, query: &'a TableQuery) -> RecordFuture<'a> {
        Box::pin(async move {
            let (rows, total) = self
                .repository
                .page(query.offset(), query.per_page(), query.search(), query.sort())
                .await
                .map_err(|error| {
                    tracing::warn!(%error, "users page load failed");
                    RecordError::new("用户列表暂时无法加载，请稍后重试。")
                })?;
            let records = rows.into_iter().enumerate().map(|(index, row)| Record::keyed(row, "id", index));
            Ok(RecordPage::new(records).with_total(total))
        })
    }
}
```

`record_loader(...)` 把产品手里已有的异步查询函数直接包成数据源，不必写 trait impl。`Record::keyed` 从指定字段取行身份，字段缺席时回落到行序号；行 key 进入 `data-livecell-key`，morph 因此能按行复用 DOM。`RecordPage::with_total` 给出总数才渲染页码条，只给 `with_more` 时退化成上一页/下一页。

`TableQuery::new().cursor_pagination()` 选择游标分页，标准页码分页仍为默认模式。数据源从 `query.cursor()` 读取不透明边界，并用 `RecordPage::with_cursors(previous, next)` 返回前后游标；第一页也必须返回此标记，即使两端都为空。`TableState` 拒绝查询模式与返回模式不一致的数据源，避免把游标误当成 offset。游标模式只显示上一页与下一页，不显示页码和总页数。`previous_url`、`next_url` 可直接用于自定义导航。

搜索、筛选、排序、分组和每页条数变化会清空游标，列显隐不改变边界。`MemoryRecords` 支持按分组、排序和唯一记录键翻页；游标模式要求每行都有唯一的标量键，不允许按行序号补键。Fly 的可选 SeaORM 服务按完整主键补齐排序，支持复合主键、混合升降序和可空排序列；升序空值在前，降序空值在后。每次只查询 `per_page + 1` 行来判断下一页，不执行总数统计或 offset 扫描。

游标只是查询边界，不是授权凭证，也不提供加密。内存和 SeaORM 游标包含查询条件及排序值，限制为 16 KiB，解析失败或查询不匹配时拒绝加载。数据源仍必须在每次加载时应用可信 scope。删除边界记录不会使下一页失效，但并发修改排序字段可能移动记录；游标不提供跨请求的数据快照保证。自定义 service 可以使用自己的 token 格式。

`RecordError` 的文案原样显示给最终用户，表格不记录日志；数据源自己记录内部错误，再返回不含 SQL、连接串或堆栈的固定文案。`load` 遇到可重试错误时保留上一页记录并额外渲染一行 `role="alert"` 的错误。`RecordError::permanent` 包含权限拒绝，表格会清空记录、总数、分组和选中集合，即使启用了 `keep_selection_on_reload`。后续成功加载可以恢复记录，但只有新的选择事件才能恢复选中集合。

每张表以表名为前缀独占一组 URL 键：

| 键 | 含义 |
| --- | --- |
| `<表>_search` | 搜索词 |
| `<表>_sort` | 排序列，空串表示不排序 |
| `<表>_dir` | `asc` 或 `desc`，缺省 `asc` |
| `<表>_page` | 1-based 页码，`TableQuery::offset()` 给出 0-based 偏移；只在页码模式下读取 |
| `<表>_cursor` | 不透明游标，空串表示第一页；只在游标模式下读取 |
| `<表>_per_page` | 每页条数，夹在 `1..=MAX_PER_PAGE` |
| `<表>_f_<名>` | 一维筛选，空串表示清除 |
| `<表>_s_<列>` | 单列搜索词 |
| `<表>_group` | 分组列，空串表示不分组 |
| `<表>_group_dir` | 分组方向，`asc` 或 `desc` |
| `<表>_cols` | 可见列名，逗号分隔 |

分页模式只由 `with_defaults` 决定，URL 不能把游标表切回页码或反之，与 wire 事件一致。普通查询键等于 `with_defaults` 时不写进 URL；游标模式保留 `<表>_cursor=` 来标识第一页。筛选值按同名默认值的 JSON 形状回解：bool、数字、逗号分隔的数组与 JSON object；没有默认形状时按字符串收下，解不出目标形状时清掉这一维而不是塞进一个错类型。其他表的键与未知键原样保留，重复键取最后一个。

表格控件写在 `field:$table.<表>.<键>` 命名空间下（纯数字表名在 field path 中写成 `_<表>`，例如 `$table._2024`，否则 store 会把 `$table` 建成数组并冲掉同页其他表的状态；URL 键前缀仍用原表名）：`search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`f_<名>`、`s_<列>`、`group`、`group_dir`、`cols` 与 `selected`。`page` 和 `cursor` 事件只在对应分页模式下生效。拖拽重排是动作而不是字段，wire 目标是 `$table.<表>.$reorder`，参数 `[from, to, key]`，`TableState::reorder` 按 key 在应用时的这一页找被拖的行、落点按渲染时的位移平移，解回 `TableReorder`；key 已不在这一页或落点越界时返回 `None`。`field:` 前缀让一条更新既写进 field store 又送到组件 `event`，浏览器的 restore 回放因此带着表格状态一起回来。工具条里的筛选控件用 `TableState::filter_path` 取名字。行内编辑列绑定到 `$table.<表>.$edit.<列>:<行 key>`，列名与行 key 都做转义。`Table::edit(ctx, event)` 把事件解回 `TableEdit { column, key, value }` 并在服务端复核：列必须是本表声明的可编辑列（`TableColumn::accepts_edit`，默认拒绝）且 `visible` 按表级上下文求值为真（列显隐开关是用户偏好，不参与复核），行必须在当前页，该行的 `disabled` 求值为假，下拉值必须在选项内，开关与勾选框只收布尔值；任一不满足返回 `None`。前端的 disabled 与选项只是展示，handler 只写回 `Table::edit` 放行的编辑，service 仍按可信 `Viewer` 表达租户与行级条件。

`selectable()` 给每行加选择框、给表头加整页选择按钮。选中集合是当前页 key 的数组，只活在 field store 的 `$table.<表>.selected` 里，既不进 URL 也不改变查询，因此一次能选中的上限就是 `MAX_PER_PAGE`（100），跨页全选不在合同内。整页选择按钮发出意图 `{"$page": true}`，`TableState::handle` 在应用时把它解析成那一刻这一页的 key，并经 `EventContext::write_field` 把 key 数组写回 `$table.<表>.selected`，store 与快照里不留意图，重挂与跨节点重挂后新的 `TableState` 读回同一选中集合；再勾选或取消任一行时改回浏览器写入的数组。`bulk_actions` 的求值根是合成记录 `{"selected": [...], "count": n}`，它是渲染时的集合，只用于决定按钮是否出现；handler 执行批量动作时用 `TableState::selection(context.field_store())` 取应用时的选中集合，不用按钮参数里的 key。`row_actions` 的求值根是整条记录。翻页、排序与筛选都会导航到新地址，旧 page 连同选中集合一起释放。

查询一变，选中集合当场失效：`selection_stale` 置位后 `TableState::selected` 返回空集合，批量动作因此不会作用到已经不在结果集里的记录上。这与 Filament 的 `deselectAllRecordsWhenFiltered` 默认开启一致，需要保留时写 `TableState::keep_selection_on_reload`。失效只由 `selection_stale` 在服务端表达，store 里的数组不改写；用户下一次勾选带回完整数组即自愈。

筛选器是 `TableFilter` 实现。内置四种：`SelectFilter`（单选或多选）、`TernaryFilter`（是/否/全部）、`DateRangeFilter`（一维展开成 `<键>_from` 与 `<键>_to` 两个键）与 `CustomFilter`（任意 `Schema`）。它们渲染进折叠的筛选面板，已生效的维度另外渲染一条指示带与清除链接。同一个筛选值经 URL 与经 wire 回传解出同一种 JSON 形状，回解规则以 `TableState::defaults` 里该维的默认值为准。

汇总与分组由数据源提供，渲染层只负责插行：`RecordPage::with_summaries` 给整表汇总，`RecordGroup` 给一段连续行的组头与组汇总。列用 `summarize()`、`summarize_using(...)` 与 `summary_label(...)` 声明怎么渲染这个值，翻页因此不改变汇总。列显隐用 `toggleable()` 与 `toggleable_hidden()`，可见列写进 `<表>_cols`。`width` 与 `align` 各写一条声明，同时设置时两条都在 `style` 里。

`MemoryRecords` 把整份数据放在进程内存里，适合示例、测试与小数据集。查询带能力声明时，它只按声明过的路径筛选、单列搜索、排序和分组，其余条件直接跳过；全局搜索比对 `MemoryRecords::searchable` 指定的路径，未指定时只比对声明了单列搜索的键。不带声明的查询来自服务端代码，全局搜索比对全部顶层标量。它是数据的一份进程本地副本，不是共享存储：换进程重挂后 `TableState` 会从 URL 重建出同一个查询，但新进程读到的是自己那一份数据，原进程内发生过的写入不恢复。要在 N>1 下拿回同一批记录，`RecordSource` 必须读全集群可读的存储。

列是普通类型。内置列覆盖文本、图标、图片、颜色与四种行内编辑控件；第三方列只需持有一个 `Column` 并实现 `TableColumn` 的 `column()` 与 `cell()`，就能与内置列混排并声明自己的 `ElementKind` 槽位。`column_builders!`、`column_link_builders!` 与 `column_edit_builders!` 一次生成与内置列一致的链式 builder。列名是记录内的点分路径，`team.name` 直接取嵌套字段；排序键默认等于列名，`sortable_by` 可以指定另一个。`TextColumn::html` 是唯一的 trusted HTML 逃生口，其余路径一律 escape，`url` 与 `ImageColumn::src` 经 `safe_href` 白名单。

`examples/livecell-foundation` 的 `/users` 是可运行证据：内存数据源、从 query 恢复的查询、事件应用后导航，以及排序、分页、筛选面板、列显隐、分组、汇总行、行选择、批量归档与行动作。

## 只读详情与仪表盘

`Infolist` 把一条记录写成 `<dl>` 只读详情，`Widgets` 把一组卡片铺成仪表盘栅格。两者与 `Table` 同层，都是普通 `SchemaComponent`，用 `context.render(...)` 求值。

三条边界对两者同时成立：

1. 不取数。记录与数值由调用方在 `mount` 或 `event` 里取好后传进来，`render` 是同步的，组件内没有 `RecordSource` 这类取数入口。
2. 不轮询。刷新走既有的用户动作或 realtime 推送，组件不注册定时器，也不产生自己的事件。
3. 图表在服务端渲染成 inline SVG。坐标全部由 `Bounds` 与 `Plot` 算好写进属性，浏览器不参与绘制，页面因此不需要第二套 JS bundle，morph 能直接替换整段 SVG。

`Infolist::make` 收一条 `Value` 或一个算出记录的闭包，渲染时求值根换成这条记录，entry 的取值路径因此相对记录本身：`customer.team.name` 一路下钻，缺失路径与 JSON `null` 都落到 entry 自己的 placeholder，`false` 与 `0` 仍然显示。内置 entry 覆盖文本、图标、图片、颜色、布尔、地址、代码、键值对、数组与对象数组：`ListEntry` 把数组展开成一串 badge 并按 `limit` 折成 `+N`，`RepeatableEntry` 给对象数组的每一项嵌套一个子 `<dl>`，子 entry 以该项为求值根，`KeyValuesEntry` 把对象写成键值表，`BooleanEntry` 按真假换图标、颜色与文字，`UrlEntry` 渲染成链接，`CodeEntry` 渲染成 `<pre><code>`。`Split` 把 entry 与任意 `SchemaComponent` 按权重排成一行。`TextEntry::limit` 按 char 计数截断，多字节字符不会被切成半个码位。取值一律经 `Html::text` 转义，颜色走 `css_color` 白名单，图片地址走 `safe_href` 白名单，被拒的取值退回纯文本或占位。

```rust,ignore
use kxed_livecell_sdui::{Infolist, ListEntry, RepeatableEntry, TextEntry};

Infolist::make(record.clone())
    .entry(TextEntry::make("id").label("Order").copyable())
    .entry(TextEntry::make("customer.team.name").label("Team"))
    .entry(TextEntry::make("note").placeholder("no note"))
    .entry(ListEntry::make("tags").limit(3))
    .entry(
        RepeatableEntry::make("lines")
            .entry(TextEntry::make("sku").inline())
            .entry(TextEntry::make("qty").label("Quantity").inline()),
    )
```

entry 通用装饰由 `Entry` 一次给全：`tooltip`、`url` 与 `open_in_new_tab`、`align`、`hidden_label`、`default`、`column_span[_sm|_md|_lg]`、`copyable`、`size`、`weight`、`color`、`icon` 与 `icon_position`、`badge`，以及与字段同形的八个内容槽。`default` 与 `placeholder` 的分工是：`default` 参与格式化、截断与 badge，`placeholder` 只是空值占位。

自定义 entry 只需持有一个 `Entry` 并实现 `InfolistEntry` 的 `entry()` 与 `value()`，就能与内置 entry 混排；`entry_builders!` 一次生成全套链式 builder，`entry_common_builders!` 是不含 `icon` 与 `color` 的变体，供 `IconEntry`、`ColorEntry` 这类把两者当作取值映射的 entry 使用。`Entry::new` 的第二个参数是这个 entry 自己的 `ElementKind` 槽位。`TextEntry::trusted_html` 是唯一的 raw HTML 逃生口，调用方必须自己清洗，且它不与 `limit`、`prefix`、`suffix` 组合。

`Widgets` 是卡片容器，列数由容器宽度决定，卡片只用 `column_span` 表达自己想占几列，页面不声明断点。`WidgetChrome` 拥有 heading、description、footer、跨度与可见性，所有卡片共用同一套外壳。`StatWidget` 铺一组 `Stat` 数字块，每块可带描述、图标、语义色与一条 sparkline；`ChartWidget` 支持 `Bar`、`Line`、`Area`、`Doughnut` 四种图形，`labels` 给 x 轴刻度（超过 8 个按等距抽稀），`legend(false)` 关掉图例，没有任何有限取值时渲染 `empty_message` 而不是一张空 SVG。非有限与超量级取值不参与定界，写进属性的坐标一律经 `svg_number` 夹成有限小数，`NaN` 与 `Infinity` 不会进入 `viewBox`、`points` 或 `d`。

```rust,ignore
use kxed_livecell_sdui::{ChartKind, ChartSeries, ChartWidget, Color, Stat, StatWidget, Widgets};

Widgets::new()
    .widget(
        StatWidget::make()
            .heading("Order summary")
            .column_span(2u8)
            .stat(Stat::make("Revenue", "$ 1380.00").color(Color::Success).chart(trend.to_vec())),
    )
    .widget(
        ChartWidget::make(ChartKind::Line)
            .heading("Revenue trend")
            .labels(["D1", "D2", "D3"])
            .series(ChartSeries::new("Revenue", trend.to_vec()).color(Color::Primary)),
    )
```

自定义 widget 持有一个 `WidgetChrome` 并实现 `Widget` 的 `chrome()` 与 `body()`，`widget_chrome_builders!` 生成与内置 widget 一致的外壳 builder。序列颜色只接受 `Color` 语义色或过 `css_color` 白名单的字符串，被拒时退回按序号取色，记录内容不会写进 inline style。

`examples/livecell-foundation` 的 `/detail` 是可运行证据：一个 Infolist 渲染嵌套路径、数组与对象数组，一组 Widget 含统计卡加 `Bar` 与 `Line` 两种图表，刷新按钮换一段取值后由 morph 替换 SVG。tooltip、`column_span` 与 `default` 也在这一页上。

## 校验与提交面

一条 `Rule` 同时回答三件事：映射成哪些 HTML 约束属性、服务端怎么判定、失败说什么。规则写在字段旁边，浏览器提示与服务端结论因此不会分叉。

```rust,ignore
TextInput::make("email")
    .label("Email")
    .rule(Rule::required())
    .rule(Rule::email())
    .live()
```

内置规则共 28 条：`required`、`required_if`、`required_unless`、`min_length`、`max_length`、`size`、`min_value`、`max_value`、`between`、`multiple_of`、`email`、`url`、`regex`、`alpha`、`alpha_num`、`alpha_dash`、`numeric`、`integer`、`starts_with`、`ends_with`、`in_values`、`not_in`、`confirmed`、`same`、`different`、`accepted`、`declined`，以及 `custom` 与 `custom_with_key`。

映射到控件的属性只有 `minlength`、`maxlength`、`min`、`max`、`pattern`、`step` 与 `inputmode`。`required` 与 `aria-required` 由 `requires_value(ctx)` 单独判定，因此 `required_if` 这类条件规则也能在 render 时点亮必填。`type` 不由规则写入：同一条规则可能挂在 textarea 或 select 上，改 `type` 会毁掉控件。组件自己声明的同名属性只在规则没有声明时才写默认值，`NumberInput` 因此不会用 `step="any"` 盖掉 `Rule::integer()` 的 `step="1"`。

空值只触发 `required` 家族、`accepted`、`declined` 与 `custom`；其余规则对空值放行，可选字段留空不会误报格式错误。空值判定是缺席、`null`、只含空白的字符串、空数组与空对象，`false` 与 `0` 不算空。

文案默认是简体中文并带 `:attribute` 占位。占位取 `validation_attribute`，缺省取 label，再缺省取字段名。整条覆盖用 `Rule::message(...)`，按规则 key 覆盖用 `Field::validation_message(key, ...)`，key 就是 `Rule::key()` 的返回值。

`Rule::regex(pattern, description)` 实现的是 HTML `pattern` 属性语义的整串匹配，支持字面量、`.`、字符类与范围、`\d \D \w \W \s \S`、`(...)` 与 `(?:...)` 分组、选择 `|`，以及 `* + ? {n} {n,} {n,m}` 与懒惰后缀。服务端先按浏览器 `v` flag 的语法解析，再翻译给 `regex` crate 以线性时间判定；`v` flag 拒绝的写法（字符类里未转义的 `( ) [ ] { } / - \ |`、双写保留标点、非语法字符的转义、给锚点加量词）服务端同样拒绝，因为浏览器遇到非法 pattern 会静默忽略整条约束。`.` 不匹配 `\n \r    `，`\s` 与 JavaScript 同义，`\d \w` 只含 ASCII。lookahead、lookbehind、反向引用与 `\b` 不在支持范围内，遇到它们一律判不通过。三条 fail-closed 上限是 pattern 最长 512 字符、被判定文本最长 4096 字符、编译后的自动机最大 256 KiB；解析失败或超限同样判不通过。`alpha`、`alpha_num`、`alpha_dash` 与 HTML `pattern` 共用同一份匹配器，两侧结论一致。

批量入口是 `Validator`。handler 在写库之前把一组字段与当前 field store 交给它：

```rust,ignore
if !contact::validator().report(&self.form, context) {
    return Ok(());
}
```

`report` 产出与 `ClosureCtx::validation_error` 同形的 `BTreeMap<String, Vec<String>>`，逐条写进 `EventContext::invalidate`，与手写 `invalidate` 走同一条回传通道。只要结果不要副作用时用 `run`、`run_as`、`run_in` 或 `is_valid`。

提交面由 `Dehydrate` 与 `Dehydrator` 表达。声明式管线先跑 `trim`、`strip_characters`、`transform`，作者闭包 `dehydrate_state_using` 后跑且能从 `ctx.state()` 读到管线结果。`Dehydrator` 逐字段改写而不是重建 store，因此 table state 这类非字段条目原样保留；被排除的字段整条路径消失，数组下标越界时直接放弃而不替 store 扩容。

集合字段与标量字段用同一条取值规则：field store 与组件 state 的合并视图里已有该路径的数组时以它为准，`TagsInput::tags`/`values`、`KeyValue::entries`、`Repeater::items` 与 `Builder::blocks` 的声明值只是 default。可见的集合字段在渲染时把渲染方式登记给 runtime（按视图或按声明值，见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)），第一次 `$field.*` 或下标写入之前 runtime 据此在 store 里建立数组，删除第一个声明项因此只删掉这一项。`Repeater` 与 `Builder` 的条目 key 取 `id`，其次 `key`（字符串或整数），缺席时退回下标，与 runtime 引用条目的身份同一规则；从 store 重建条目时按 key 对回声明项，沿用其 schema 与标题。`FormState::current(context.fields())` 与 `submit` 取 `FieldView::merge`：runtime 的 field store 按渲染的同一规则叠在装载值上，再补上按声明值展示的集合，因此同一条消息里 runtime 消费的 `$field.*`、声明值物化、重挂回放以及用户没动过的声明值集合都进入提交面。

选项类字段 `Select`、`ToggleButtons` 与 `CheckboxList` 的已选值经 `Field::bind_values` 取得，遵守 `Field::bind` 的同一合同：合并视图里该字段已有取值（字符串、数字、布尔或它们的数组，空数组表示清空）时以它为准，`value`/`values` 只是 default。标量字段走 `bind`，`Checkbox` 与 `Toggle` 走 `bind_bool`；自定义字段读取声明值时同样只经这三个入口。

`Repeater` 与 `Builder` 的复制按钮发 `$field.duplicate [name, index, identity]`，按钮不带条目值；runtime 在应用时复制该条目的当前值，只保留渲染时登记的子字段：条目里页面可见渲染过的字段（`Builder` 另带 `kind`），装载记录里未渲染的键不写进 HTML，也不复制进新条目。路径在条目的正常渲染中顺带记录，不另做一遍渲染；以预览形态展示的块没有渲染表单字段，复制出的新块只带 `kind`。自定义新增动作仍收到 `[index, key]`（`Builder` 为 `[index, key, kind]`），由组件自己找回记录。

`format_state_using` 与 `after_state_hydrated` 是水合钩子。取值路径固定为 raw -> `after_state_hydrated` -> state，再 state -> `format_state` -> 渲染文本，无论值来自 field store 还是 `value(...)` 声明的 default 都生效。`bind_bool` 同样跑状态钩子，但 checkbox 没有展示文本，`format_state` 在这条路径上没有落点。

`required` 与星号是两件事：`required` 决定 HTML `required` 与判定，`mark_as_required` 只决定 label 星号。`mark_as_required` 未显式设置时跟随解析后的必填状态，全员必填的表单因此可以整体关掉星号。

服务端边界必须记住：

- disabled 字段不带 `data-livecell-restore`，并且 `Field::dehydrated` 默认返回 `None`。浏览器只按 `value != defaultValue` 判脏，devtools 去掉 `disabled` 属性再改值就能写进 field store，因此服务端一侧必须自己排除。需要保留提交时显式写 `.saved(true)`。
- `visible` 求值为假的字段不参与 `Validator` 判定，`Field::dehydrated` 也默认返回 `None`：错误无处显示，切换条件之前留下的旧值不进提交面。`.saved(true)` 同样可以保留它。
- `Repeater` 与 `Builder` 交给 `Validator` 或 `Dehydrator` 时，服务端按 store 里的条目做一次收集渲染，把子字段展开成 `lines.0.qty` 这类限定名，逐条执行 required、规则、disabled 与 visible。`block_previews` 下同样按表单展开，因为预览只改变展示。被排除的容器连同全部子字段一起离开提交面。
- 表格的选中集合只取当前页记录里存在的 key，去重后最多 `MAX_PER_PAGE` 个；浏览器写进 `$table.<表>.selected` 的其他 key 被丢弃。
- 表格的选中集合在查询变化时失效。`TableState::apply_event` 判定结果集变化后置位 `selection_stale`，`TableState::selected` 与 `wire::selected` 在此期间返回空集合，批量动作不会作用到已经不在结果集里的记录上。这与 Filament 的 `deselectAllRecordsWhenFiltered` 默认开启一致，关闭开关是 `TableState::keep_selection_on_reload`。用户下一次勾选带回完整数组即自愈，`from_query_string` 也会复位该标志。
- modal 表单字段写在 `$modal:<action key>` 命名空间下。作用域是单个路径段（key 经转义），数字 key 因此不会被 store 当成数组下标而扩容；两个 modal 用同名字段不会共用一份状态，页面级同名字段也不受影响。handler 用 `modal_field(key, field)` 拼 store 路径，`Action::resolved_key(ctx)` 交出 key。

`examples/livecell-foundation` 的 `/a` 是可运行证据：一组带规则的字段、保存时的批量校验、提交面上的 `trim` 与小写归一，以及一个被排除在提交面之外的 disabled 字段。

## 编辑器字段

`RichText`、`CodeEditor` 与 `MarkdownEditor` 是三个编辑器字段。三者的字段值都是纯字符串，走与其他字段完全相同的 field store、校验与提交面，没有第二套状态通道。

浏览器库按字段挂载。`plugins/livecell/sdui/assets/vendor/` 内 vendor 了 Trix 2.1.19 的 UMD 产物、Prism 1.30.0 的 core 与七份语言 component，来源与 SHA-256 记在同目录的 `README.md`。它们由字段自己的 `script!(file:)` 随 `Html` 上浮。页面没有用到对应字段就一个字节都不下载，它们也不进 `runtime.js` bundle。Prism 的 core 必挂且排在 language component 之前。

仓库不 vendor Trix 官方的 `trix.css`。它有 469 行，超过 code-shape 的 350 行上限，而 Trix 的编辑能力不依赖它。工具栏与正文排版在 `assets/richtext.css` 里用 `--kxed-*` 变量重写。

```rust,ignore
use kxed_livecell_sdui::{CodeEditor, CodeLanguage, MarkdownEditor, RichText, RichTextTool};

RichText::make("body").label("Body").toolbar(&[RichTextTool::Bold, RichTextTool::Italic, RichTextTool::Link])
CodeEditor::make("config").language(CodeLanguage::Toml).line_numbers().rows(20u16)
MarkdownEditor::make("readme").label("Readme").rows(16u16)
```

`RichText` 渲染成 `.kxed-rich-text-editor` 容器，里面依次是承载值的 hidden input、`<trix-toolbar>` 与 `<trix-editor>`。wire 属性只挂在 hidden input 上，因为 browser runtime 的取值、防抖与 restore 只认 input、select、textarea 三种元素。回传由容器上的 `x-on:trix-change` 向 hidden input 派发一个冒泡的 `input` 事件完成。runtime 委托原生事件，`trix-change` 这样的自定义事件需要先转换成原生 `input`。`RichTextTool` 覆盖十三个工具，默认值等于 Trix 默认工具栏去掉附件按钮。

`CodeEditor` 把 `<pre class="kxed-code-editor-highlight"><code>` 与 `<textarea>` 叠在同一个网格区域，可选的行号列占第一列。`CodeLanguage` 覆盖 core 自带的 markup、css、clike、javascript，以及各带一份 component 的 rust、json、bash、sql、python、yaml、toml。默认值 `PlainText` 输出 `language-none`。语言是构造期取值而不是 `Closure`，因为 component 脚本必须在渲染前登记进字段资产。Tab 插入一级缩进且不跳焦点，Shift+Tab 退一级。行首没有缩进可退时不拦截默认行为，键盘焦点不会被困住。

`MarkdownEditor` 的预览在服务端渲染，浏览器不加载任何 Markdown 库。`.kxed-markdown-wrap` 依次放工具栏、`<textarea>` 与预览区，字段默认带 `LiveBinding::input().debounce(400)`，预览随既有 livecell 往返重渲染。转换基于 pulldown-cmark，开启 tables、strikethrough、task lists 与 footnotes 四个扩展。`markdown_to_html` 与 `markdown_body` 也可以脱离字段单独用于只读展示。

三条安全边界：

1. Trix 产出的是浏览器来的 HTML，属于不可信输入。字段只把值写进 hidden input 的 `value` 属性并按属性规则转义，`<trix-editor>` 永远渲染成空元素。框架不提供把这个值当 trusted HTML 回写页面的方法，直接回写就是存储型 XSS；要展示富文本的产品必须自己在 service 层清洗。
2. Markdown 不透传原始 HTML。过滤器是有状态的：`Tag::HtmlBlock` 开始到结束之间的全部事件整段丢弃，块外的 `Event::Html` 与 `Event::InlineHtml` 逐个丢弃，跨空行的 `<script>`、注释与拆成多个事件的行内标签都不会到达页面，标签之间的文字按普通文本保留。链接与图片只放行 `http`、`https`、`mailto` 与无 scheme 的相对路径，`javascript:` 与 `data:` 连同承载它们的标签一起丢掉；开始标签的判定按嵌套顺序入栈，结束标签取栈顶判定，链接里嵌图片时各自成对放行或丢弃；判定前先剥掉空白与控制字符，认不出的 scheme 按拒绝处理。
3. 代码高亮是客户端行为，首屏 `<code>` 是转义后的纯文本。浏览器只写 `textContent` 不写 `innerHTML`，代码里的 `<script>` 与 `<img onerror>` 始终是文本节点。morph 会把 token 元素换回纯文本，字段附带的脚本因此监听 `kxed:morph.updated` 重新上色。重新上色派发的 `input` 事件不冒泡，否则它会与 document 上的 model 监听互相触发成环。

两条使用约束：`RichText` 不要配 `.live()`，服务端 patch 触发的 morph 会重建 `<trix-editor>` 的内容；Trix 的附件上传不在合同内，产品侧不要暴露拖拽或粘贴图片入口。


## 面板与导航

SDUI 提供面板的三段式布局、导航树与仪表盘组件，Fly 在其上提供 Panel 注册、权限、Resource 与账户流程。两层都使用既有的 LiveComponent 生命周期。

### 页面文案与 Document

`LiveComponent` 的 `title()`、`heading()` 与 `subheading()` 默认返回 `None`，`PageChrome::capture` 在 mount 之后抓一次，`title_or(fallback)` 在组件没有声明标题时回落到请求路径。本机首屏与 N>1 转发渲染走同一条取值，同一页在两条路径上标题一致。

`Document` 除了必需的 `main`，它接受 `sidebar`、`topbar` 与 `breadcrumb` 三个可选具名 slot。`set_body_attribute` 往 `<body>` 写属性，属性名经同一套校验挡住能撑破标签的取值。重名 slot 直接报 `DocumentError::DuplicateSlot`：两个 `main` 会渲染出两份 `data-livecell-page`，browser runtime 只会挂到其中一个上。

深色模式的首屏属性由 `<head>` 末尾的内联脚本写入，早于首次绘制，因此不闪白。属性名是 `THEME_ATTRIBUTE`（`data-kxed-theme`），存储键是 `THEME_STORAGE_KEY`（`kxed-theme`）。写入的是偏好值本身，取值为 `system`、`light` 或 `dark`，不是解析后的配色。runtime 加载后用同样的规则重写同一个属性。

`Viewer` 携带可信 subject、tenant 和可选登录 session 绑定。面板需要的显示名、头像、角色与租户列表由宿主通过 `ViewerProfile` SPI 提供，使用 `install_viewer_profile_source` 注入，`Viewer::profile()` 是取值入口。未注入时返回全空的 `ViewerProfile`，页面照常渲染。注入是进程级的，一个进程只能装一次。`UserMenu::from_profile` 与 `TenantSwitcher::from_profile` 直接消费显示信息，不建立权限。

### 布局与导航

`PanelLayout` 渲染 sidebar、topbar 与 content 三段。内容最大宽度是 `ContentWidth` newtype，内置 `Narrow`、`Normal`、`Wide`、`Full` 四档，`custom(name, max)` 可以再加。它输出一个 `--kxed-content-max` 变量加一个 `data-kxed-content` 档位属性，不引入 utility 刻度。

sidebar 折叠态写在 `data-kxed-sidebar` 上。服务端先写默认值，Alpine 接管后改同一个属性，首帧因此不闪。折叠偏好存 localStorage，键是 `PanelLayout::SIDEBAR_STORAGE_KEY`，不回传服务端。`topbar_start`、`topbar_end`、`sidebar_header`、`sidebar_footer` 与 `header_action` 五个插槽收 `Closure<Html>`。

可折叠侧栏在窄屏默认关闭。打开时提供遮罩、关闭按钮、Escape 与 Tab 焦点约束，内容区暂时 inert；关闭后焦点返回触发按钮。桌面折叠偏好独立保留，浏览器存储不可用时仍能操作。`fixed_sidebar` 和 `without_sidebar` 不启用这套折叠交互。

导航必须在 mount 里预先算好可见树。授权裁决是异步的，`render` 是同步的，两者不能在同一个调用里完成：

```rust,ignore
fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
    let path = context.path().to_string();
    let viewer = context.viewer().clone();
    Box::pin(async move {
        self.navigation = navigation().resolve(self.access.as_ref(), &viewer, &path).await?;
        Ok(())
    })
}
```

`Navigation` 只是声明：分组、条目、图标、徽标、排序、激活判定与可见性。`Navigation::resolve` 返回 `Result<ResolvedNavigation, String>`：按 parent 重新嵌套、按 sort 稳定排序，把整棵树里全部需要裁决的目标（`public()` 条目与空 url 容器除外）按先序交给一次 `NavigationAccess::allows_all`，再对放行条目求值异步可见性，最后标好激活分支并丢掉空分组。嵌套与声明先后无关，同级按声明顺序排列；parent 成环的条目留在顶层。父条目被拒时整棵子树消失，子项的裁决与父项同批发出，结果按祖先链合取。`render` 只读这棵已经算好的树。不裁权时用同步的 `resolve_public`，它不求值异步可见性。

裁决分三种结果：`Ok(true)` 放行，`Ok(false)` 明确拒绝并隐藏该条目及其子树，`Err` 表示裁决本身失败，整次 `resolve` 以这个错误结束，不返回半棵树，调用方据此让本次 mount 或 event 失败而不是把失败当成拒绝。`allows_all` 的结果条数必须与输入相同，否则同样以错误结束；默认实现逐条调用 `allows`，同时在途最多 `NAVIGATION_CONCURRENCY`（8）个，宿主可以覆盖它，只校验一次会话再批量裁决。`NavigationItem::visible_for(NavigationVisibility)` 挂一条按 viewer 异步求值的可见性，只对已放行的条目调用，同样最多 8 个在途；`Ok(false)` 隐藏条目及其子树，`Err` 让 `resolve` 失败。它与同步的 `visible` 分工不同：后者在 render 时求值，只决定展示。

裁决入口是 `NavigationAccess`，`navigation_access(闭包)` 是适配器，闭包返回 `Result<bool, String>`，`AllowAllNavigation` 全放行。它与 engine 侧宿主注入的 `NavigationAuthorizer` 是两个接口：后者裁决 navigate 与 remount 的目标路径，前者裁决导航里显示哪些条目。宿主应当把两者接到同一个 authz 服务上，否则会出现「看得见但点不开」或者相反的情况。

`NavigationBadge::deferred()` 让首屏只渲染一个空壳，推送端用 `navigation_badge_target(key)` 定位、`navigation_badge_html(key, text, color)` 生成内容，经 `EventContext::morph` 送达。`Breadcrumb::from_navigation` 按激活分支生成层级，最后一段强制渲染成带 `aria-current="page"` 的纯文本而不是链接。`SubNavigation` 复用同一套激活判定，渲染在内容区顶部。


`Dashboard` 是 header、body、footer 三段 widget 栅格，可配基础与三档断点的列数以及 widget 排序，复用 本文的 widget 与响应式栅格，不新造断点体系。

`ResourcePage` 提供标题和页头动作，`FormState` 管理表单回填与恢复，`render_form` 接收应用提供的提交按钮和取消链接。它们不调用业务 service。Resource、CRUD、关联及租户数据约束由 [Fly](FLY.md) 定义。

## 认证表单

这里的组件只负责呈现。用户名、密码和可选 TOTP 的业务流程由应用或 Fly 提供。`LoginForm` 给出 username、password 与 remember 三个字段，autocomplete 分别是 `username` 与 `current-password`。密码走 `TextInput::password()`，因此默认敏感：值不进 `data-livecell-store` 快照，重挂后为空。

原生 HTTP 表单可以使用 `AccountPage`、`AccountForm` 和 `AccountInput`。页面按 builder 调用顺序组合内容与表单，生成标题、标签、错误或成功反馈，支持 `lang`、`class` 和应用自有 `style`。`document(csrf)` 把宿主提供的 token 写入每个 POST 表单；组件不生成或验证 token，也不建立 session。密码输入不回显值，不进入 Livecell 字段模型。`AccountInput::error` 把校验错误渲染在该输入下方，并以 `aria-invalid` 与 `aria-describedby` 关联。Fly host 使用这些通用组件，并显式附加自己的后台主题。

TOTP 分三个表单。

`TotpChallenge` 是六位数字验证。控件带 `inputmode="numeric"` 与 `autocomplete="one-time-code"`，`Rule::regex("[0-9]{6}")` 同时产出 `pattern` 属性与服务端判定。

`TotpSetup` 展示密钥与 otpauth URI，两者只读可复制并排除在提交面之外。二维码是 `qr(Html)` 插槽，不引入二维码库。恢复码列表配一个 `Rule::accepted()` 的确认框。

`TotpDisable` 要求当前密码或验证码二选一。判定挂在密码字段上，错误因此只出现一次。

四个表单各自给出 `schema()`、`validator()` 与可选的 `submit(Action)`。`SimplePage` 是配套的窄页面壳，用于登录这类不在面板骨架里的页面。

这些组件只提供认证表单。RFC 6238 计算、密钥生成、时间窗口与漂移容忍由宿主认证 service 实现，不能因为渲染了 TOTP 表单就认为认证流程已经建立。

框架不提供邮件通道，因此不实现密码重置、邮箱验证、更换邮箱或邮件 MFA。账号找回流程由应用定义。

## 表单和动作状态

`FormState::scoped(modal_scope(key))` 只捕获和提交对应 modal 的字段，校验错误保留完整命名域。普通表单不提交 `$table`、`$modal` 等框架状态。行内与批量动作的 modal 从页面 store 恢复输入，不从记录或页面的同名字段补值。`Table::row_action` 与 `bulk_action` 追加单个动作，复数形式 `row_actions` 与 `bulk_actions` 替换整组。browser 的 `message.completed` hook 带 `valid`，Modal 只在目标匹配且校验通过时关闭；应用可以向 `modal_scope(key)` 写入校验错误，显示整个动作的失败原因并保留弹窗。

## 样式与资产

组件使用普通 CSS 文件、语义 class 或 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。`Style` 与 `Script` 随 `Html` 交给 runtime 去重和安装，详见 [资产交付](LIVECELL.md#资产交付)。
