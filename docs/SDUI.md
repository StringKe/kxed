# SDUI 组件合同

`kxed-livecell-sdui` 是类似 Flux UI 的通用组件库，提供字段、布局、动作、表格、详情、仪表盘和页面外壳，可以脱离 Fly 使用。组件只消费 [Livecell runtime](LIVECELL.md) 的生命周期、HTML、字段存储和事件，不执行 SQL 或业务 service。SDUI 不持有 Resource、账户权限、租户流程或后台专用设计；这些由基于 SDUI 的 [Fly](FLY.md) 应用层组织。

依赖方式见 [SDUI README](../plugins/livecell/sdui/README.md)，自定义组件见 [扩展指南](LIVECELL-COMPONENT.md)。遇到不认识的名字查 [术语表的 Livecell、SDUI 与 Fly](GLOSSARY.md#livecellsdui-与-fly)。

## Schema 与求值

产品层按职责分为 `schema`、`fields`、`layouts` 和 `actions`。`Closure<T>` 属于 schema 求值内核，不属于某个字段；静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Schema` 保存产品节点而不是预先 render 的 HTML，`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和操作。产品组件组合 `HtmlXXXX`，不把 `.live()`、`.label()`、`.error()` 或 `.action()` 写进 HTML 层。

`LiveComponent::schema_state()` 提供当前 component 的结构化 schema 状态，默认是 `Value::Null`。runtime 层的 `RenderCtx` 不认识字段与布局类型，求值产品组件的 `render(component)` 由 schema 层的扩展 trait `SchemaRender` 为它补上，作用域内 `use kxed_livecell_sdui::SchemaRender` 后按 `ctx.render(...)` 调用。求值时，`ClosureCtx` 同时暴露当前字段的 `name()`、字符串 `state()`、`validation_error(field)`、`viewer()` 和 `operation()`；`get(path)` 可读取 schema state 的直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 直接 render 的 `Direct`，因此 visible、required、label、format 和 action 参数闭包可以基于跨字段状态、身份和本次 render 阶段求值，而不把业务状态放进 Alpine。

```rust
use kxed_livecell::elements::{HtmlButton, HtmlH1, HtmlSection, ToHtml};
use kxed_livecell::Html;
use kxed_livecell_sdui::TextInput;

# fn page() -> Html {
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
# }
```

产品 action 使用结构化 call，不把业务参数拼入 action 名称：

```rust
# use kxed_livecell_sdui::*;
# fn load_view() -> Button {
Button::make("Load view")
    .action("loadUserView")
    .arguments([
        serde_json::json!(142),
        serde_json::json!({"tableFilters": {"country": {"values": ["us", "ca"]}}}),
    ])
    .metadata(|ctx: &ClosureCtx<'_>| serde_json::json!({"operation": format!("{:?}", ctx.operation())}))
# }
```

需要确认或附加字段的操作使用同一 action call，只把开合留在 Alpine：

```rust
# use kxed_livecell_sdui::*;
# fn delete_user() -> Action {
Action::make("deleteUser")
    .label("Delete")
    .arguments([serde_json::json!(142)])
    .modal(
        Modal::make("Delete user")
            .description("This cannot be undone")
            .schema(Schema::new().component(TextInput::make("reason").live())),
    )
# }
```

`Action` 没有 modal 时直接 render 为结构化 call。没写标题的 modal 按用途取缺省标题：`requires_confirmation()` 这类纯确认框是「执行这个操作？」（文案键 `sdui-modal-heading`），给了 `schema` 的表单对话框（`modal_schema` 或 `Modal::schema`）取 action 的按钮文字，例如「导出」；`modal_heading` 或 `Modal::make` 写了标题时总按写的。modal 表单字段写在 `$modal:<action key>` 命名空间下，两个 modal 用同名字段不共用状态，handler 用 `modal_field(key, field)` 读取。面板带 `role="dialog"`、`aria-modal`、`aria-labelledby`、可选 `aria-describedby`、右上角带 `aria-label` 的关闭按钮，以及首尾相接的焦点陷阱；Escape、取消、关闭与 backdrop 都把焦点还给触发按钮。modal 的 open/close 由 runtime 的 `kxedDisclosure` 组件管理，字段仍是 server state；只有匹配该 action 的 `message.completed` hook（browser runtime 同时以 `kxed:message.completed` window event 派发）才关闭默认 modal，失败和 validation 不会被浏览器伪装成成功。默认 Modal 只是可替换产品 UI，第三方仍可用 hook、directive 和 `HtmlXXXX` 实现自己的 overlay。

action 外观由 `ActionChrome` 一次给全：label 与 `hidden_label`、`visible`、`authorize`、`icon` 与 `icon_position`、`tooltip`、`badge` 与 `badge_color`、`keybindings`、`color`、`size`、`variant`、`disabled`、附加 class 与属性、Alpine 指令与 assets。`keybindings` 渲染为触发按钮上的 `data-livecell-shortcut`（JSON 数组，`ActionChrome::shortcut_bindings()` 给出），由 runtime 匹配按键并点击按钮；`.kxed-action` 外壳只在有 modal 或快捷键提示时出现。`.alpine(directive, expression)` 与 `extra_attribute` 写入的表达式只能用 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)。`Button`、`Link`、`Action` 与 `ActionGroup` 都持有它，因此外观与授权只有一套实现；`authorize` 求值为假时整个 action 不渲染，不是渲染成禁用。`<a>` 没有原生 `disabled`，`disabled()` 或 `disabled_if(..)` 成立的 `Link` 与被 scheme 白名单拒绝的 URL 走同一条路径：不写 `href` 与 `data-livecell-navigate`，写 `aria-disabled="true"`、`tabindex="-1"` 与 `data-kxed-disabled`；禁用外观按 `data-kxed-disabled` 选择，忙碌态写的 `aria-disabled` 不改变外观。

`badge` 缺省排在文字之后。按钮只有图标（`hidden_label` 加 `icon`）时取正方形，与其他图标按钮同宽，徽标改为叠在图标右上角、以 `badge_color` 填充的实心角标。

`ActionGroup` 把一组 action 收进以分组 chrome 为触发按钮的 [Menu](#menu)，或用 `inline()` 并排渲染；页头与表格行的「更多」因此是同一个组件。`overflow(n)` 平铺前 n 个，见该节。`DeleteAction`、`EditAction`、`ViewAction`、`CreateAction`、`ReplicateAction` 是配好 label、颜色与确认文案的构造函数，不绑定任何持久化语义。按钮主次按 Ant 规范，每个区域只留一个主按钮：

| 构造函数 | 按钮外观 |
| --- | --- |
| `EditAction`、`ViewAction`、`ReplicateAction` | 中性的 `Color::Default` 描边按钮 |
| `DeleteAction` | 触发按钮是 `Color::Danger` 描边按钮，确认框里的提交按钮才是 danger 实心按钮 |
| `CreateAction` | 主色实心 |

`Color::Default` 对应 Mantine default variant，是 `ActionChrome` 的缺省颜色，需要中性按钮时不用 `Color::Gray`。主按钮显式写 `primary()`（即 `color(Color::Primary)`），`CreateAction` 已经写好。`size(Size)` 写 `data-kxed-size`，四档高度见[尺寸体系](#尺寸体系)。

`arguments(...)` 与 `metadata(...)` 都收 `impl IntoClosure`：`arguments` 接 `[Value; N]` 数组、`Vec<Value>` 或按行取值的 `|ctx: &ClosureCtx| Vec<Value>` 闭包，`metadata` 接 `Value` 或产出它的闭包，其中 metadata 只有求值为非空 JSON object 时才输出。Button render 为经过 attribute escape 的 `data-livecell-params` 和 `data-livecell-metadata`；browser 委托层解析后写入 `calls[].params/metadata`。handler 以 `ComponentOperation::Call { params, metadata }` 读取规范结构，事件参数始终视为不可信输入。

`HtmlXXXX` 只建模 tag、全局属性、已实际使用的元素专用属性和子节点。`TextInput`、`Textarea`、`Select`、`Checkbox`、`Radio`、`Toggle`、`Button` 和 `Link` 才拥有字段外壳、默认语义 class 与 Livecell binding。`html!` 继续作为手写 markup 入口，`HtmlXXXX` 不替代它，也不构成新的语言级 DSL。

`ElementKind` 是主题槽位而不是字段类型，也不参与分派：它是一个 newtype，持有一串默认 CSS class 和「是否叠加输入基类」的标记。内置槽位是 `ElementKind::FIELD`、`ElementKind::TEXT_INPUT` 这类关联常量。应用与第三方 crate 用 `ElementKind::new(classes)` 声明容器与装饰槽位，用 `ElementKind::input_control(classes)` 声明输入控件槽位；后者让 `Field::new` 先写入 `ElementKind::INPUT` 的 kxed-input 再写入槽位自身的 class，因此自定义控件与内置 `TEXT_INPUT` 共用同一套输入外观。槽位取值用 `default_classes()` 和 `has_input_base()`。新增槽位不改 schema 层源码，主题只需为新 class 补样式。

自定义字段是普通 Rust 类型，schema 层没有字段注册表。类型持有一个名为 `field` 的 `Field`，在构造函数里用 `Field::new(name, kind)` 拿到全部通用 chrome 状态；render 时用 `Field::bind`、`Field::bind_bool` 或 `Field::prepare` 得到 `PreparedField`，把 `control_attributes()` 套到真实控件元素上（checkbox、radio、select、range 与 color 不认 `readonly`，改套 `choice_control_attributes(ChoiceControlKind)`，规则见[交互状态](#交互状态)），再交给 `PreparedField::wrap(control, chrome, extra_class)` 补上 wrapper、label、hint、helper、error 与 assets。

`kxed_livecell_sdui::schema::field_api::field_builders!(MyField)` 一次生成与内置字段一致的链式 builder，覆盖 label、helper_text、hint、error、required、disabled、readonly、placeholder、prefix/suffix、live、debounce、visible、inline、alpine、class、extra_attribute、style、script、sensitive，以及校验（`rule`、`rules`、`validation_attribute`、`validation_message`、`mark_as_required`）、状态钩子（`format_state_using`、`after_state_hydrated`、`dehydrate_state_using`、`saved`、`trim`、`strip_characters`、`transform`）与排版（`autofocus`、`hidden`、`tooltip`、`column_span[_sm|_md|_lg]`、`copyable`、八个内容槽）。disabled、readonly 与不可见的字段缺省不进提交面，规则见[校验与提交面](#校验与提交面)。

只需要其中一组时用 `field_class_builders!`、`field_input_attribute_builders!`、`field_live_builders!`、`field_visibility_builders!`、`field_alpine_builders!` 或 `field_asset_builders!`，不持有 `Field` 的布局与动作组件用 `component_asset_builders!(assets)`。

最后 `impl SchemaComponent for MyField` 让它直接进入 `Schema`、`Section`、`Grid`、`Tabs` 和 `Repeater`，与内置字段同层组合。

<!-- 不编译：`Rating` 的字段与 `stars` 函数定义在 examples/livecell-custom-field，名字也与内置 `Rating` 字段相同 -->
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

自定义字段不需要额外的 trait 方法就能进入 `Validator::from_schema` 与 `Dehydrator::from_schema` 的派生范围：render 经过 `Field::bind`、`bind_bool`、`bind_values` 或 `prepare` 时字段就被收集。

`examples/livecell-custom-field` 是这条扩展路径的可运行证据：`Rating` 星级评分字段完全定义在 example crate 内，只依赖 facade 的 `livecell-sdui` feature，声明 `demo-rating` 与 `demo-rating-star` 两个自有槽位并附带自己的 CSS 文件，与内置 `TextInput` 一起放进同一个 `Section`。

## 字段事件

字段通过 `LiveBinding` 声明更新时机，通过 `EventAction` 声明业务动作：

```rust
# use kxed_livecell_sdui::*;
# use std::time::Duration;
# fn default_for(name: &str) -> String { format!("{name}@example.com") }
# fn fields() {
TextInput::make("name").required().live();
TextInput::make("query").live_with(LiveBinding::new().on_change().on_blur().on_focus().debounce(Duration::from_millis(200)));
TextInput::make("search").live_with(LiveBinding::input().throttle(Duration::from_millis(300)));
TextInput::make("title").live_with(LiveBinding::new().on_blur());
TextInput::make("code").live_with(LiveBinding::new().on_enter());
TextInput::make("lookup")
    .on(DomEvent::Focus, EventAction::new("opened"))
    .on(DomEvent::Blur, EventAction::new("validate").value())
    .on(DomEvent::KeyDown, EventAction::new("search").key("Enter").value().prevent_default());
TextInput::make("email")
    .label(|ctx: &ClosureCtx<'_>| format!("Email ({})", ctx.name()))
    .placeholder(|ctx: &ClosureCtx<'_>| format!("Enter {}", ctx.name()))
    .value(|ctx: &ClosureCtx<'_>| default_for(ctx.name()))
    .required_if(|ctx: &ClosureCtx<'_>| ctx.state().unwrap_or_default().is_empty());
# }
```

`live()` 是 input 触发的服务端字段更新，默认 debounce 为 150 ms。`live_with` 可组合 input、change、focus、blur 与 Enter；没有 input 时默认立即更新，也可显式设置 debounce。时长参数一律收 `std::time::Duration`，写进 `data-livecell-debounce` 与 `data-livecell-throttle` 时取整数毫秒；`EventAction`、表格搜索、可编辑列、全局搜索、Tooltip 与 HoverCard 的延时，以及通知的存活时长都是同一种写法。`throttle(interval)` 首次立即发送，在间隔内保留最后一次值，到期发送；持续输入不会无限延后。debounce 与 throttle 互斥，最后设置的策略生效。中文输入法组合期间不发送中间 input，也不响应确认候选词的 Enter；组合结束后发送最终输入。事件只读取绑定控件自身，不把子控件的冒泡输入解释为父模型值。

SDUI 字段同样可以用 `on(DomEvent, EventAction)` 绑定原生事件动作；支持的事件、参数规则，以及字段更新与动作同时触发时的合并发送，见 [Livecell 的 Render 和 morph](LIVECELL.md#6-render-和-morph)。业务 handler 仍必须验证参数和权限。

此 API 对齐 Livewire 的常见交互语义，不解析 `wire:*` 属性或 PHP 表达式。Livewire 4.x 的普通 `wire:model` 默认延迟到动作提交，`.blur`、`.change`、`.enter` 与 `.live` 可组合；不写 `live` 的 SDUI 字段同样延迟，改过的值随下一次动作批次提交，见 [非 live 字段随表单提交](LIVECELL.md#6-render-和-morph)；这里的 `LiveBinding` 专门声明服务端更新，本地联动使用 `$get`/`$set`。对应交互定义见官方文档：[wire:model](https://livewire.laravel.com/docs/4.x/wire-model)、[actions](https://livewire.laravel.com/docs/4.x/actions)。

底座同时支持：

1. 配置链；
2. 全部取值方法上的 `Closure<T>`（静态量或 `Fn(&ClosureCtx<'_>) -> T`）；
3. 自定义 component 或整页 component。

## 表格

`Table` 是 schema 层的列表组件，把一页记录写成 `<table>`。它由三部分组成：`TableState` 持有查询、上一次成功取回的一页记录与加载状态；`RecordSource` 是取数的唯一入口；`TableColumn` 决定每一列渲染成什么。取数只发生在 `mount` 与 `event`，`render` 是同步的，只把已经取回的记录写成 HTML。

窄屏表格在独立区域内横向滚动，保留列关系和完整操作标签。该区域可用键盘聚焦；表格的 `caption` 同时作为区域的可访问名称，应用应提供能区分多张表的标题。弹窗只在打开时处理全局关闭事件，关闭后焦点返回对应触发按钮。

表格状态是上一段状态归属规则的直接应用：搜索词、排序、页码、每页条数与筛选全部进 URL，`TableState` 不从进程内存恢复任何一维。三条入口都接同一份状态。全局与单列搜索词在写入 `TableQuery` 时截到 `MAX_SEARCH_CHARS`（256 个字符），每页条数夹在 `1..=MAX_PER_PAGE`；页码不设上限，越过总数的页由数据源直接返回空页。

页码模式下数据源报了总数而当前页已越过最后一页时，`TableState::load` 把页码退到最后一页（总数为 0 时退到第 1 页）再取一次，与 `PaginationState::set_total` 一致：删掉末页唯一一行、批量删光整页或打开过期的深链接，看到的都是仍有数据的页。退页后 `matches_location()` 为假，产品在 event 里调用 `sync_url` 把地址改成这一页，Fly 列表的删除与动作已经这样做；mount 时退页只改查询与链接，地址留到下一次 event 再改。游标模式与不报总数的数据源没有最后一页可退，越界页照原样显示为空。

<!-- 不编译：`LiveComponent` 的 `mount` 与 `event` 方法体，读写所在组件的 `self.table` -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.table.read_location(ctx.path(), ctx.query());
    self.table.load().await;
    Ok(())
}

async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    if self.table.handle(&event, ctx).await == TableEvent::Reload {
        self.table.sync_url(ctx);
    }
    Ok(())
}
```

浏览器只能驱动表格声明过的查询维度。`Table::capabilities()` 从表格声明收集 `TableCapabilities`：`sortable` 列的排序键、`searchable` 列的单列搜索键、已登记 `TableFilter` 的筛选键、`group` 下拉的分组列，以及工具条 `searchable()` 打开的全局搜索。构造状态时把它交给 `TableState::declare`，必须在 `read_location` 之前：

```rust
# use kxed_livecell_sdui::*;
# use std::sync::Arc;
fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name").sortable().searchable())
        .filter(SelectFilter::make("role"))
        .searchable()
}

# fn users_state(source: SharedRecordSource) -> TableState {
let table = TableState::new("users", source);
let capabilities = users_table(&table).capabilities();
let table = table.declare(capabilities);
# table
# }
```

没有声明的键不报错，也不回显。`TableUrl::decode` 跳过未声明的 `<表>_sort`、`<表>_group`、`<表>_f_<名>`、`<表>_s_<列>` 与未开放的 `<表>_search`，查询保持 `with_defaults` 的值；wire 上的同类事件返回 `Unchanged`，查询不变，`sync_url` 也不会把这些键写回地址。默认排序列与默认分组列可以翻转方向，因为它们的顺序本来就可见。不经 `TableFilter` 注册的自定义筛选控件要用 `TableCapabilities::filters` 补上键，再 `merge` 进表格声明。不调用 `declare` 时浏览器只能翻页、改每页条数和切换列显隐。

`TableState::load` 交给数据源的查询带着 `TableQuery::capabilities()`，其中包含声明与 `with_defaults` 里的服务端维度。自定义 `RecordSource` 可以据此再做一次白名单检查。`capabilities()` 为 `None` 表示查询完全由服务端代码构造，没有经过 URL 或 wire。

`TableState::apply_event` 按表名精确匹配后返回三态：`Ignored` 表示目标不属于本表，调用方必须原样放行给其他组件；`Unchanged` 表示已应用但查询没变；`Reload` 表示查询变了。`handle_event` 在 `Reload` 时顺带取数；组件的 `event` 用 `handle`，它在 `handle_event` 之外把应用时解析出的整页选择写回 field store。`sync_url` 走 `EventCtx::navigate`：新地址上重新 mount 一次，旧 page 随即释放，因此浏览器回退、粘贴链接与换进程重挂都落回同一页。一页放多张表时，`users` 的翻页不会落到 `users_archive` 上。

数据源只有「按查询取一页记录」一个语义，没有查询构造器、关系或迁移概念，SQL、HTTP、缓存与内存集合都能实现它：

```rust
# use kxed_livecell_sdui::*;
# use serde_json::Value;
# struct UserRepository;
# impl UserRepository {
#     async fn page(&self, _offset: u64, _limit: u32, _search: &str, _sort: Option<&TableSort>) -> Result<(Vec<Value>, u64), String> {
#         Ok((Vec::new(), 0))
#     }
# }
# struct Users { repository: UserRepository }
impl RecordSource for Users {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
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
    }
}
```

`TableState::new` 与 `ListState::new` 直接收实现了 `RecordSource` 的值，也收 `SharedRecordSource`；同一个数据源要交给多处时用 `SharedRecordSource::new(source)` 包一次再 clone。`record_loader(...)` 把产品手里已有的异步查询函数直接包成 `SharedRecordSource`，不必写 trait impl。`Record::keyed` 从指定字段取行身份，字段缺席时回落到行序号；行 key 进入 `data-livecell-key`，morph 因此能按行复用 DOM。`RecordPage::with_total` 给出总数才渲染页码条，只给 `with_more` 时退化成上一页/下一页。

表格区自上而下是查询表单（`FiltersLayout::Query`）、工具条、已生效筛选条、批量操作条、表格与分页条，对应 Ant 列表页的布局。工具条起始侧（`kxed-table-toolbar-search`）放全局搜索与筛选入口，末尾侧（`kxed-table-toolbar-options`）依次放 `toolbar` 里的产品动作、分组、密度与列设置。分页条贴在表格下方末尾侧，`per_page_options` 的条数下拉排在页码之后；内容不足一页时不渲染分页条，声明了条数选项且有记录时仍保留，用户才能改回条数。页码条与独立 `Pagination` 共用 `page_items` 折叠：首尾各留一页、当前页两侧各留一页，总页数超过 7 时其余页码写成 `aria-hidden` 的省略号（`kxed-pagination-ellipsis`，与页码按钮等宽），省略号至少代表两页，翻页时按钮位置不移动。

`TableQuery::new().cursor_pagination()` 选择游标分页，标准页码分页仍为默认模式。数据源从 `query.cursor()` 读取不透明边界，并用 `RecordPage::with_cursors(previous, next)` 返回前后游标；第一页也必须返回此标记，即使两端都为空。`TableState` 拒绝查询模式与返回模式不一致的数据源，避免把游标误当成 offset。游标模式只显示上一页与下一页，不显示页码和总页数。`previous_url`、`next_url` 可直接用于自定义导航。

搜索、筛选、排序、分组和每页条数变化会清空游标，列显隐不改变边界。`MemoryRecords` 支持按分组、排序和唯一记录键翻页；游标模式要求每行都有唯一的标量键，不允许按行序号补键。Fly 的可选 SeaORM 服务按完整主键补齐排序，支持复合主键、混合升降序和可空排序列；升序空值在前，降序空值在后。每次只查询 `per_page + 1` 行来判断下一页，不执行总数统计或 offset 扫描。

游标只是查询边界，不是授权凭证，也不提供加密。内存和 SeaORM 游标包含查询条件及排序值，限制为 16 KiB，解析失败或查询不匹配时拒绝加载。数据源仍必须在每次加载时应用可信 scope。删除边界记录不会使下一页失效，但并发修改排序字段可能移动记录；游标不提供跨请求的数据快照保证。自定义 service 可以使用自己的 token 格式。

`RecordError` 的文案原样显示给最终用户，表格不记录日志。组件库或应用的错误可以用 `with_builtin_message(builtin.message(key))` 带上一份 `Builtin` 目录的条目（`RecordError::translated(builtin.message(key))` 是可重试错误的简写，`message()` 取条目的英文），表格在 render 时按 page locale 显示 `localized_message(ctx)`，`message()` 仍是给日志用的原文；mount 与事件里同样传所在的 ctx，参数规则见[界面语言](#界面语言)。

SDUI 自己产生的取数错误都带 `sdui-record-error-` 开头的条目：`MemoryRecords` 的游标失效、游标过长与记录 key 不唯一，`RecordSource::children` 的默认实现，以及数据源返回的分页方式与查询不一致。Fly 的 `ResourceError` 有同名同义的一组方法，两者互相转换时带着目录条目。数据源自己记录内部错误，再返回不含 SQL、连接串或堆栈的固定文案。`load` 遇到可重试错误时保留上一页记录并额外渲染一行 `role="alert"` 的错误。`RecordError::permanent` 包含权限拒绝，表格会清空记录、总数、分组、展开行数据和选中集合，即使启用了 `keep_selection_on_reload`。后续成功加载可以恢复记录，但只有新的选择事件才能恢复选中集合。`RecordError::forbidden` 是永久错误的一种，表格只渲染 `data-state="forbidden"` 的无权限行（`forbidden_heading` 加错误文案），不再显示空态或错误行。

记录 key 缺失或重复、数据源返回的分页方式与查询不一致是开发配置问题，重试不会变好：错误行只写「列表无法翻页」「列表无法加载」加「请联系管理员处理」，不带重试按钮；具体原因由 `kxed::livecell` target 的 warn 日志记下，字段 `reason` 取 `missing_key`、`duplicate_key` 或 `pagination_mode_mismatch`。

表体按状态区分四种行，都带 `data-state`：尚未取回任何一页时渲染 `skeleton_rows` 行骨架（`loading`，第一行带 `loading_label` 读屏提示），取数成功但没有记录时渲染空态（`empty`），读取失败渲染错误行（`error`），无权限渲染 `forbidden`，标题取 `forbidden_heading`，`forbidden_actions(..)` 放回到允许访问的上一级这类出路，空态动作不出现在无权行里。可重试错误的错误行带一个重试按钮，点击发出 `TableState::reload_action()`（`$table.<表>.$reload`），`apply_event` 见到它按原查询返回 `Reload`，按钮在往返期间由 runtime 写 `aria-busy`；永久错误重试只会得到同样结果，错误行只有文案。已有数据时重新取数不清空表体，只在滚动区上叠一层半透明遮罩，旧数据保持可读：浏览器在请求往返期间给触发控件（翻页、排序、导航时是页面根）写 `data-kxed-busy="true"`，服务端在 `Loading` 状态下带着上一页渲染时给外层写 `aria-busy="true"`，两者都触发遮罩，遮罩在 `--kxed-delay-busy` 之后才淡入，短往返看不到闪烁。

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
| `<表>_order` | 用户排过的列顺序，逗号分隔；只保留声明过的列名，未列出的列按声明顺序接在后面 |
| `<表>_density` | `large`、`middle`（缺省）或 `small` |

分页模式只由 `with_defaults` 决定，URL 不能把游标表切回页码或反之，与 wire 事件一致。普通查询键等于 `with_defaults` 时不写进 URL；游标模式保留 `<表>_cursor=` 来标识第一页。筛选值按同名默认值的 JSON 形状回解：bool、数字、逗号分隔的数组与 JSON object；没有默认形状时按字符串收下，解不出目标形状时清掉这一维而不是塞进一个错类型。其他表的键与未知键原样保留，重复键取最后一个。

表格控件写在 `field:$table.<表>.<键>` 命名空间下（纯数字表名在 field path 中写成 `_<表>`，例如 `$table._2024`，否则 store 会把 `$table` 建成数组并冲掉同页其他表的状态；URL 键前缀仍用原表名）：`search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`f_<名>`、`s_<列>`、`group`、`group_dir`、`cols`、`order`、`density`、`selected`、`expanded`、`details`、`draft_<名>` 与 `filters_open`。`page` 和 `cursor` 事件只在对应分页模式下生效。

拖拽重排是动作而不是字段，表格容器渲染 `data-livecell-reorder="$table.<表>.$reorder"`，行带 `draggable="true"`、`data-livecell-reorder-index` 与 `data-livecell-reorder-key`，drop 时 runtime 以参数 `[from, to, key]` 调用该动作；`TableState::reorder` 按 key 在应用时的这一页找被拖的行、落点按渲染时的位移平移，解回 `TableReorder`；key 已不在这一页或落点越界时返回 `None`。

`field:` 前缀让一条更新既写进 field store 又送到组件 `event`，浏览器的 restore 回放因此带着表格状态一起回来。全选、展开、列移动、筛选展开这类意图按钮渲染为 `data-livecell-update="<目标>"` 加 `data-livecell-update-value="<JSON>"`，由 runtime 委托发送，不写 Alpine 表达式。工具条里的筛选控件用 `TableState::filter_path` 取名字。行内编辑列绑定到 `$table.<表>.$edit.<列>:<行 key>`，列名与行 key 都做转义。

`Table::edit(ctx, event)` 把事件解回 `TableEdit { column, key, value }` 并在服务端复核，任一条件不满足返回 `None`：

| 复核对象 | 放行条件 |
| --- | --- |
| 列 | 本表声明的可编辑列（`TableColumn::accepts_edit`，默认拒绝），且 `visible` 按表级上下文求值为真；列显隐开关是用户偏好，不参与复核 |
| 行 | 在当前页，且该行的 `disabled` 求值为假 |
| 下拉值 | 在选项内 |
| 开关与勾选框的值 | 布尔值 |

前端的 disabled 与选项只是展示，handler 只写回 `Table::edit` 放行的编辑，service 仍按可信 `Viewer` 表达租户与行级条件。

`selectable()` 给每行加选择框、给表头加整页选择按钮。选中集合是当前页 key 的数组，只活在 field store 的 `$table.<表>.selected` 里，既不进 URL 也不改变查询，因此一次能选中的上限就是 `MAX_PER_PAGE`（100），跨页全选不在合同内。整页选择按钮发出意图 `{"$page": true}`，`TableState::handle` 在应用时把它解析成那一刻这一页的 key，并经 `EventCtx::write_field` 把 key 数组写回 `$table.<表>.selected`，store 与快照里不留意图，重挂与跨节点重挂后新的 `TableState` 读回同一选中集合；再勾选或取消任一行时改回浏览器写入的数组。选中非空时表格渲染一条 `ActionBar`（见下文「批量操作条」），`bulk_actions` 渲染在其中，求值根是合成记录 `{"selected": [...], "count": n, "available": m}`，它是渲染时的集合，只用于决定按钮是否出现与是否禁用；handler 执行批量动作时用 `TableState::selection(ctx.field_store())` 取应用时的选中集合，不用按钮参数里的 key。`row_actions` 的求值根是整条记录。翻页、排序与筛选都会导航到新地址，旧 page 连同选中集合一起释放。

查询一变，选中集合当场失效：`selection_stale` 置位后 `TableState::selected` 返回空集合，批量动作因此不会作用到已经不在结果集里的记录上。这与 Filament 的 `deselectAllRecordsWhenFiltered` 默认开启一致，需要保留时写 `TableState::keep_selection_on_reload`。失效只由 `selection_stale` 在服务端表达，store 里的数组不改写；用户下一次勾选带回完整数组即自愈。

筛选器是 `TableFilter` 实现。内置四种：`SelectFilter`（单选或多选）、`TernaryFilter`（是/否/全部）、`DateRangeFilter`（一维展开成 `<键>_from` 与 `<键>_to` 两个键）与 `CustomFilter`（任意 `Schema`）。同一个筛选值经 URL 与经 wire 回传解出同一种 JSON 形状，回解规则以 `TableState::defaults` 里该维的默认值为准。

`filters_layout(FiltersLayout)` 选择筛选区排布，三种排布共用同一组筛选器、`<表>_f_<键>` URL 键与 `TableState`：

| 排布 | 位置 | 生效时机 |
| --- | --- | --- |
| `Panel`（缺省） | 工具条里的折叠面板，已生效的维度另外渲染一条指示带与清除链接 | 控件改动即生效 |
| `Query` | 工具条上方的栅格查询表单（对标 ProComponents QueryFilter），`role="search"` | 「查询」提交，「重置」恢复默认 |
| `Light` | 工具条里一行筛选标签（对标 LightFilter），标签显示字段名与值摘要，点开浮层编辑 | 浮层里「应用」提交 |

`Query` 与 `Light` 的控件绑到草稿 `$table.<表>.draft_<键>`（`PreparedFilter::drafting`），草稿事件返回 `Unchanged`，只收已声明的筛选键，不进 URL；重挂时 store 回放把草稿送回 `apply_event`。「查询」「应用」与「重置」是动作 `$table.<表>.$filters`，参数 `["submit"]` 或 `["reset"]`，不经 field store，重挂回放不会再执行一次。提交把全部草稿按默认值形状并进查询；重置丢弃草稿，把筛选恢复成 `with_defaults` 的值，搜索词与排序不变。两者都清掉 store 里的草稿并返回 `Reload`，页面照常调用 `sync_url`。`CustomFilter::make` 收一份固定 Schema，字段名由产品用 `TableState::filter_path` 取，任何排布下改动都即生效。`CustomFilter::bound(label, keys, build)` 在每次渲染时用当前排布的 `PreparedFilter` 构造 Schema，字段名取 `PreparedFilter::field_name(key)`：`Panel` 里是 `$table.<表>.f_<键>`，`Query` 与 `Light` 里是草稿 `$table.<表>.draft_<键>`，与内置筛选器一样等提交才进入查询，重置时一并清掉；要让草稿控件显示已生效的值，用 `PreparedFilter::value` 或 `text` 给字段设初值。

查询表单按列宽自动铺开，操作区贴在最后一行末尾。`visible_filter_count(n)` 设折叠时显示的筛选项数（缺省 `DEFAULT_VISIBLE_FILTERS` = 3），其余项带 `hidden` 留在 DOM 里；筛选项多于 n 时出现展开按钮，按钮带 `aria-expanded` 与 `aria-controls`，写绝对布尔值到 `$table.<表>.filters_open`，事件返回 `Unchanged`，展开状态不进 URL。浮层筛选的触发按钮带 `aria-haspopup="dialog"`、`aria-controls` 与随开合变化的 `aria-expanded`，浮层开合与焦点由 runtime 的 `kxedDisclosure` 组件管理，规则同 `Popover`；单项清除（读屏名「清除文字 + 字段名」）与全部清除都是导航链接。摘要取 `TableFilter::summary`，缺省从 `indicator` 去掉 `<标题>: ` 前缀。文案用 `filter_texts(FilterTexts)` 整组替换，样式由 `plugins/livecell/sdui/assets/filter-layout.css` 随 `Html` 上浮。

脱离表格时用 `FilterState` 加 `QueryFilter` 或 `LightFilter`。`FilterState` 没有数据源，只持有筛选、草稿与展开状态，事件规则与表格相同；它与被筛选的 `List` 同名时共用同一组 URL 键，`handle` 返回 `Reload` 后 `sync_url` 导航，`ListState::read_location` 从新地址解出同一组筛选：

```rust
# use kxed_livecell_sdui::*;
# use std::sync::Arc;
# fn status_filter() -> SelectFilter { SelectFilter::make("status") }
# fn feed(source: SharedRecordSource) {
let filters = FilterState::new("feed");
let capabilities = QueryFilter::make(&filters).filter(status_filter()).capabilities();
let filters = filters.declare(capabilities.clone());
let list = ListState::new("feed", source).declare(capabilities);

// render 里，`filters` 是组件持有的同一份 FilterState：
QueryFilter::make(&filters).filter(status_filter()).visible_filter_count(2);
# let _ = list;
# }
```

汇总与分组由数据源提供，渲染层只负责插行：`RecordPage::with_summaries` 给整表汇总，`RecordGroup` 给一段连续行的组头与组汇总。列用 `summarize()`、`summarize_with(...)` 与 `summary_label(...)` 声明怎么渲染这个值，翻页因此不改变汇总。列显隐用 `toggleable()` 与 `toggleable_hidden()`，可见列写进 `<表>_cols`；按表级条件去掉一列写 `visible(..)` 或 `hidden_if(..)`，导航项、布局容器、时间线条目、仪表盘部件与 `LoadingOverlay` 同样成对提供这两个 setter。`width` 与 `align` 各写一条声明，同时设置时两条都在 `style` 里。

列设置与视图偏好都是 URL 状态，分享链接、浏览器回退与换进程重挂后按同一套设置渲染。`reorderable_columns()` 在列设置面板里给每列加上移、下移按钮，按钮发意图 `{"$move": "<列名>", "by": -1 或 1}`，`handle` 在应用时相对当前顺序挪一格，把完整顺序写回 `$table.<表>.order` 并进入 `<表>_order`；顺序只接受 `Table::capabilities()` 收集的列名。表格缺省 middle 密度（行高 47），内容稀疏的独立表用 `density(TableDensity::Large)` 放宽，`with_density_select()` 在工具条放密度下拉，用户选择写进 `<表>_density`，表格元素的 `data-density` 随之改变，各档取值见 [尺寸体系](#尺寸体系)。列显隐、列顺序与密度都返回 `Unchanged`，页面在 `!TableState::matches_location()` 时调用 `sync_url` 把它们写回地址。不经渲染的出口（例如导出）用 `Table::visible_column_names(&viewer)` 取这个 viewer 此刻看到的列名，判定与顺序同渲染：列的 `visible` 按表级上下文求值，URL 的列显隐只作用于 `toggleable` 列。

`fixed_start()` 与 `fixed_end()` 把列贴在滚动区起止两侧，渲染时固定列分别移到最前与最后，偏移由服务端按前面固定列声明的 `width` 累加成 `calc()`，只累加数值长度（如 `8rem`、`120px`），`auto`、`max-content` 这类关键字宽度不计入偏移，所以固定列应声明数值宽度；有起始侧固定列时选择、展开与拖拽这些前导列一起贴边。`fixed_actions(width)` 让行动作列贴在末尾，`fixed_end()` 列贴在它的起始侧：`width` 是数值长度时直接计入末端偏移；是 `max-content` 这类关键字时，行动作表头带 `data-kxed-table-actions`，runtime 实测这一列的宽度，经滚动区的 `x-bind:style` 写成 `--kxed-table-actions-width`，末端固定列的偏移读这个变量，列宽随内容变化时重新测量。`scroll_x(min_width)` 给表格最小宽度，`max_height(height)` 让滚动区纵向滚动并固定表头；横向滚动离开两端时，最内侧的固定列显示阴影。RTL 下起止两侧随书写方向翻转。

树形表格由数据源给出带子行的记录：`Record::with_children` 是已取回的子行，`with_lazy_children` 表示有子行但尚未取回，`tree_records(rows, key, parent)` 把平铺行按父字段嵌成树并丢弃环与重复。`TableQuery::with_tree(parent_field)` 声明树形查询，分页、总数与游标只针对根行，`MemoryRecords` 据此只翻根行并把有子行的根标记为懒加载。首列按深度缩进（`tree_indent`）并带展开按钮，按钮发意图 `{"$toggle": key}` 到 `$table.<表>.expanded`；`handle_event` 在事件里调用 `RecordSource::children(query, key)` 取回子行，render 只读已取回的结果，懒加载失败按 `load` 的错误规则处理。

展开集合写回为 key 数组，重挂回放数组时逐层取回嵌套节点，数组最多记 1000 个 key。

树形勾选默认父子联动：勾父行带上已取回的全部后代，子行全选时父行随之勾上，取消任一节点同时取消其祖先，部分选中的父行渲染 `aria-checked="mixed"` 与 `data-livecell-indeterminate`，由 runtime 设置勾选框的 indeterminate；已勾选父行的子行在稍后取回时一并勾上。`TableState::check_strictly()` 关闭联动。`TableState::check_state(key, selected)` 给出一行勾选框的 `RowCheckState`（`Checked`、`Mixed`、`Unchecked`）。选中集合仍以当前页已取回的节点为界，上限 `MAX_PER_PAGE`。

树形表格的渲染深度硬上限是 `MAX_DEPTH`（32），根行深度为 0。深度 32 的行照常渲染，它的子行一律不输出：既不渲染成行，也不提示被截断，该行的展开按钮仍然显示，展开后看不到任何子行。数据源返回的树不受这个上限约束，超出的层级只是不显示；上限不可配置，需要更深的层级时应在数据源一侧拍平或换用 `Tree`。

`expandable(|row| ...)` 给每行加展开按钮，展开区是跨整行的单元格，闭包收到 `ExpandedRow { ctx, record, detail }`，可以放嵌套 `Table` 或 `Infolist`。`detail` 是事件里经 `RecordSource::detail(query, key)` 预取的值（默认 `null`），闭包本身不取数。单行按钮发 `{"$toggle": key}`，表头的全部展开按钮发 `{"$all": true}` 或空数组，目标都是 `$table.<表>.details`，解析后的 key 数组写回 store；重新取数会丢弃已取回的展开数据，下一次事件或重挂回放时按展开集合重新预取。

虚拟滚动与窗口化不在合同内，大数据集依靠服务端分页：一页上限 `MAX_PER_PAGE`，morph 按行 key 复用 DOM，勾选框的数组收集要求整页行都在 DOM 里，`content-visibility` 对表格行不生效。超过一页上限的连续浏览同样不在合同内，按页翻阅或收窄筛选条件。

`MemoryRecords` 把整份数据放在进程内存里，适合示例、测试与小数据集。查询带能力声明时，它只按声明过的路径筛选、单列搜索、排序和分组，其余条件直接跳过；全局搜索比对 `MemoryRecords::searchable` 指定的路径，未指定时只比对声明了单列搜索的键。不带声明的查询来自服务端代码，全局搜索比对全部顶层标量。它是数据的一份进程本地副本，不是共享存储：换进程重挂后 `TableState` 会从 URL 重建出同一个查询，但新进程读到的是自己那一份数据，原进程内发生过的写入不恢复。要在 N>1 下拿回同一批记录，`RecordSource` 必须读全集群可读的存储。

列是普通类型。内置列覆盖文本、数值、日期、图标、图片、颜色与四种行内编辑控件；第三方列只需持有一个 `Column` 并实现 `TableColumn` 的 `column()` 与 `cell()`，就能与内置列混排并声明自己的 `ElementKind` 槽位。`column_builders!`、`column_link_builders!` 与 `column_edit_builders!` 一次生成与内置列一致的链式 builder。列名是记录内的点分路径，`team.name` 直接取嵌套字段；排序键默认等于列名，`sortable_by` 可以指定另一个。`TextColumn::html` 是唯一的 trusted HTML 逃生口，其余路径一律 escape，`url` 与 `ImageColumn::src` 经 `is_safe_href` 白名单。

列的展示按 Ant 数据格式规范：

- 空值（缺失、`null`、空串）显示列的 `placeholder`，缺省是 `-`；要留空时写 `placeholder("")`。
- `NumberColumn` 默认右对齐（表头同侧）、等宽数字、整格不折行，服务端用 `format_number` 写千分位，`precision`、`group_separator`、`decimal_separator` 可调；`currency("¥")` 或 `currency("CNY ")` 固定两位小数并把货币符号写在数字前，负号在符号前（`-¥345.00`、`-CNY 345.00`），与 zh-CN、en-US 的 `Intl.NumberFormat` 货币格式一致，舍入成零的负数不带负号；`currency`、`prefix` 与 `suffix` 收 `impl IntoClosure<String>`，与 `NumberEntry` 同签名，多币种时按行取币种。计量单位写进列标题。取值不是有限数时原样显示。`viewer_locale()` 改按页面语言格式化，规则见 [界面语言](#界面语言)。
- `DateColumn` 不设 `format_state_using` 时把 ISO 8601 日期时间写成 `YYYY-MM-DD HH:mm:ss`：`T` 换成空格、去掉小数秒，不换算时区，时区标记跟在后面（`Z` 写成 `UTC`）；`datetime` 属性保留原文，`datetime(..)` 与 `TimelineItem::datetime` 同签名，改写这个机器读值。`viewer_time_zone()` 按查看者的时区显示：服务端照常写上面的 UTC 文本，`<time>` 带 `data-livecell-local-time`（`date_only` 时取值 `date`，否则 `datetime`），browser runtime 在首屏与每次 morph 之后用 `Intl.DateTimeFormat` 按浏览器时区把它改写成同形的本地时间，后跟时区简称（`2026-09-05 19:22:33 GMT+8`），`date_only` 只写本地日期；`datetime` 不带 `Z` 或时差、JS 未执行时保留 UTC 文本，前后缀留在 `<time>` 外。`TimelineItem::viewer_time_zone()` 对时间标签做同样的换算。相对时间与其他格式由产品在 `format_state_using` 里给出，这时不做换算。
- 文本单元格缺省按列宽换行，长词在任意位置断开；编号、单号这类断开就认不出的唯一识别信息写 `nowrap()`，整格保持一行，放不下时表格横向滚动，`wrap()` 撤销它。
- 时间、状态药丸与行操作不折行。行内操作超过 3 个时，用 `ActionGroup::overflow(2)` 露出两个，其余收进「更多」菜单。

`examples/livecell-foundation` 的 `/users` 是可运行证据：内存数据源、从 query 恢复的查询、事件应用后导航，以及排序、分页、筛选面板、列显隐、分组、汇总行、行选择、批量归档与行动作。

## 批量操作条

`ActionBar` 是选中集合非空时出现的操作条，对应 Mantine ActionBar 与 Ant Design 表格的批量操作提示。`ActionBar::make(target, selected)` 接收选中路径的 wire 目标与渲染期已过滤的 key，集合为空时不输出任何 DOM。它依次渲染已选数量、「全选」、「清除选择」与批量动作区：

- 外壳是 `role="toolbar"`，可访问名称缺省为 `Bulk actions`；数量文字放在 `aria-live="polite"` 的元素里，勾选变化后读屏软件播报新的数量。
- `select_all(value, available)` 声明全选按钮写入的值与可选总数，已选数达到 `available` 时按钮隐藏。范围只到当前已取回的记录；表格选中集合以当前页为界，跨页全选不在合同内。
- 清除选择向同一目标写空数组。全选与清除都经 `$kxed.request.update` 发出，`field:` 目标同时写 store 与送到组件 `event`。
- `actions(schema)` 直接复用 `Action`、`Button` 与 `ActionGroup`。数量相关的禁用写在动作上，例如 `disabled_if(|ctx| count < 2)`；危险动作用 `color(Color::Danger)` 与 `requires_confirmation()` 先弹确认。handler 仍按应用时的选中集合执行，不按按钮参数里的 key。
- 全部文案经 `ActionBarTexts`（`label`、`selected`、`clear`、`select_all`）替换，求值根与动作相同：`{"selected": [...], "count": n, "available": m}`，产品据此写出自己语言的复数形式。
- `position(ActionBarPosition::Top)` 内联在数据区上方，是缺省值；`ActionBarPosition::Bottom` 或 `sticky()` 用 `position: sticky` 贴在视口底边浮动，数据区整体滚出视口时随之离开。样式在 `plugins/livecell/sdui/assets/action-bar.css`，槽位是 `kxed-action-bar`、`kxed-action-bar-count`、`kxed-action-bar-actions`，位置 class 是 `kxed-action-bar-top` 与 `kxed-action-bar-bottom`。「全选」与「清除选择」是小号 `Color::Default` subtle 按钮，主次留给批量动作。

Table 与 List 内部用它渲染批量操作，公开 API 不变。Table 在 `selectable()` 或 `bulk_actions` 存在且选中非空时渲染，全选写意图 `{"$page": true}`，可选总数是当前页已取回的行数（树形表格含已取回的子行），与选中集合同样封顶在每页上限 100：树形表格已取回的行超过 100 时，全选按取回顺序选中前 100 个，已选数达到 100 后全选按钮隐藏；清除选择经 `TableState::handle` 应用后集合为空。`Table::selected_count_label`、`action_bar_label` 与 `action_bar_position` 配置数量文案、可访问名称与位置，全选与清除沿用 `select_all_label` 与 `clear_selection_label`。Table 的缺省位置是 `Bottom`，操作条排在数据区之后，勾选时上方的行不移动；显式选 `Top` 时整张表会下移一条的高度。List 选中为空时只显示一个写入当前页全部 key 的「全选」按钮，工具条与 `ActionBar` 同高；位置为 `Top`（List 缺省）时选中非空后整条原位换成 `ActionBar`，为 `Bottom` 时顶部工具条保留、`ActionBar` 在列表项之后浮动。数量文案是 `ListTexts::selected_count`，与 Table 的 `selected_count_label` 同一求值根，缺省同为 `sdui-action-bar-selected`（「已选 { $count } 项」）；位置与名称用 `List::action_bar_position` 与 `action_bar_label`。

## 只读详情与仪表盘

`Infolist` 把一条记录写成 `<dl>` 只读详情，`Widgets` 把一组卡片铺成仪表盘栅格。两者与 `Table` 同层，都是普通 `SchemaComponent`，用 `ctx.render(...)` 求值。详情与表单字段一一对应时用 `Infolist::from_schema(record, form)`：表单的每个顶层字段成为一条 `TextEntry`，label 沿用字段声明，敏感字段与按这条记录不可见的字段不展示。列表列与表单字段一一对应时用 `Table::from_schema(state, form)`：每个顶层字段成为一列 `TextColumn`，label 沿用字段声明，敏感字段不成列。

`Schema::field_names()` 按声明顺序给出表单的顶层字段名，不含敏感字段。它不针对任何记录收集一遍，按条件隐藏、非当前页签与向导其他步骤里的字段都在内；`Repeater` 与 `Builder` 条目里的子字段跟随容器，不单独列出。`Schema::field_label(name, page)` 给出其中一个字段按 page 语言的称呼：声明了非空 `label` 时取它，否则按字段名推导（`unit_price` 得到 `Unit price`），与表单上显示的一致；不在 `field_names` 里的名字返回 `None`。表单之外报告字段错误时（例如 Fly 导入的失败行）用它代替字段名。`Schema::project(record)` 从一条记录里只取这些字段（点号路径按嵌套对象取），记录里的其他键不进结果，用来把整条记录收窄成详情与编辑表单的初值。

三条边界对两者同时成立：

1. 不取数。记录与数值由调用方在 `mount` 或 `event` 里取好后传进来，`render` 是同步的，组件内没有 `RecordSource` 这类取数入口。
2. 不轮询。刷新走既有的用户动作或 realtime 推送，组件不向服务端轮询，也不产生自己的事件。唯一的浏览器定时器是 `Stat::countdown`：服务端只交截止时刻，runtime 的 `kxedCountdown` 组件每秒改写显示文字，到点时才可选地发一次声明过的 action。
3. 图表在服务端渲染成 inline SVG。坐标全部由 `Bounds` 与 `Plot` 算好写进属性，浏览器不参与绘制，页面因此不需要第二套 JS bundle，morph 能直接替换整段 SVG。

`Infolist::make` 收一条 `Value` 或一个算出记录的闭包，渲染时求值根换成这条记录，entry 的取值路径因此相对记录本身：`customer.team.name` 一路下钻，缺失路径与 JSON `null` 都落到 entry 自己的 placeholder，`false` 与 `0` 仍然显示。内置 entry 覆盖文本、数值、图标、图片、颜色、布尔、地址、代码、键值对、数组与对象数组：`NumberEntry` 与 `NumberColumn` 同一套格式化，构造与格式化方法同名同签名：`precision`、`group_separator`、`decimal_separator`、`prefix` 与 `suffix` 可调，`currency("¥")` 固定两位小数并把货币符号作前缀，`prefix`、`suffix` 与 `currency` 都收 `impl IntoClosure<String>`，多币种记录写 `currency(|ctx: &ClosureCtx| cell_text(ctx.get("currency")))`，列表与详情因此显示同一个字符串，取值不是数字时原样显示；`ListEntry` 把数组展开成一串 badge 并按 `limit` 折成 `+N`，`RepeatableEntry` 给对象数组的每一项嵌套一个子 `<dl>`，子 entry 以该项为求值根，`KeyValuesEntry` 把对象写成键值表，`BooleanEntry` 按真假换图标、颜色与文字，`UrlEntry` 渲染成链接，`CodeEntry` 渲染成 `<pre><code>`，长行在代码块里横向滚动、不撑宽页面，`JsonEntry` 把对象或数组渲染成只读 JSON 树。

`Split` 把 entry 与任意 `SchemaComponent` 按权重排成一行。`TextEntry::limit` 按 char 计数截断，多字节字符不会被切成半个码位。取值一律经 `Html::text` 转义，颜色走 `css_color` 白名单，图片地址走 `is_safe_href` 白名单，被拒的取值退回纯文本或占位。

```rust
use kxed_livecell_sdui::{Infolist, ListEntry, NumberEntry, RepeatableEntry, TextEntry};

# fn order(record: &serde_json::Value) -> Infolist {
Infolist::make(record.clone())
    .entry(TextEntry::make("id").label("Order").copyable())
    .entry(TextEntry::make("customer.team.name").label("Team"))
    .entry(TextEntry::make("note").placeholder("no note"))
    .entry(ListEntry::make("tags").limit(3))
    .entry(
        RepeatableEntry::make("lines")
            .entry(TextEntry::make("sku").inline())
            .entry(TextEntry::make("qty").label("Quantity").inline())
            .entry(NumberEntry::make("amount").currency("$").inline()),
    )
# }
```

entry 通用装饰由 `Entry` 一次给全：`tooltip`、`url` 与 `open_in_new_tab`、`align`、`hidden_label`、`default`、`column_span[_sm|_md|_lg]`、`copyable`、`text_size(Size)`（xs 与 sm 取 12、md 跟随正文、lg 取 16）、`weight`、`color`、`icon` 与 `icon_position`、`badge`，以及与字段同形的八个内容槽。`default` 与 `placeholder` 的分工是：`default` 参与格式化、截断与 badge，`placeholder` 只是空值占位，缺省是 Ant 数据格式的 `-`，`placeholder("")` 让 `<dd>` 留空。

Infolist 同时承担 Descriptions 的排版：`bordered()` 把每个条目画成带边框的格子，`horizontal()`（或 `layout(DescriptionsLayout::Horizontal)`）把 label 放到值左侧，`label_width("10rem")` 定 label 列宽，`size(Size)` 写 `data-kxed-size` 调整无边框条目之间的间距（xs 与 sm 同档），带边框格子的内边距用 `density(TableDensity)`（与 Table、List 同一组三档，缺省 `Middle`，写 `data-density`），`columns` 与 `columns_sm|md|lg` 按断点给列数。这些选项只改 `<dl>` 的 class、`data-kxed-size`、`data-density` 与 `--kxed-cols*`、`--kxed-infolist-label-width` 变量，条目 DOM 不变；label 宽度只接受带单位的 CSS 长度，其他取值整条丢弃。一项都不用时 `<dl class="kxed-infolist">` 与资产集合保持原样。

自定义 entry 只需持有一个 `Entry` 并实现 `InfolistEntry` 的 `entry()` 与 `value()`，就能与内置 entry 混排；`entry_builders!` 一次生成全套链式 builder，`entry_common_builders!` 是不含 `icon` 与 `color` 的变体，供 `IconEntry`、`ColorEntry` 这类把两者当作取值映射的 entry 使用。`Entry::new` 的第二个参数是这个 entry 自己的 `ElementKind` 槽位。`TextEntry::html` 是唯一按 HTML 输出取值的出口，输出前经 `sanitize_html` 白名单清洗（白名单见下文编辑器字段的安全边界），且它不与 `limit`、`prefix`、`suffix` 组合。

`Widgets` 是卡片容器，列数由容器宽度决定，卡片只用 `column_span` 表达自己想占几列，页面不声明断点。`WidgetChrome` 拥有 heading、description、extra、footer、跨度与可见性，所有卡片共用同一套外壳。卡片外观对标 Mantine Card：`--kxed-divider` 边框、`--kxed-radius-md` 圆角、`--kxed-shadow-xs` 阴影与 `--kxed-space-4` 内边距。标题行左侧是标题与说明，右侧 `extra` 放「查看详情」这类下钻入口或时间范围切换；`footer` 画在通栏分割线下，放数据来源与更新时间这类注释。

`StatWidget` 铺一组 `Stat` 指标卡，每张指标卡自己就是一张带边框、无阴影的贴地卡片，外壳只保留标题与页脚，不再套一层卡片边框。指标卡自上而下是标签、主数值、sparkline 与描述：主数值取 `--kxed-font-size-h2` 与等宽数字，标签与描述是 muted 辅助文字，图标贴右上角。`url` 把标签包成站内导航链接，点击区铺满整张卡片，地址过 `is_safe_href` 白名单，被拒时卡片不可点。

`Stat::number(label, value)` 的 `value` 收 `impl Into<StatNumber>`，`f32`、`f64` 与各宽度的有符号、无符号整数直接传，不必写 `as f64`。

`Stat::number` 在服务端按 `precision`、`group_separator` 与 `decimal_separator` 写成文本，不依赖浏览器 locale，与 `NumberColumn`、`NumberEntry` 共用 `format_number`；`currency("¥")` 与 `NumberColumn::currency`、`NumberEntry::currency` 同义，固定两位小数并把符号写进数值文本，列表、详情、统计卡与 `NumberFormatter` 因此显示同一个 `¥1,234.00`，负数写成 `-¥1,234.00`；`prefix` 与 `suffix` 贴在数值两侧，`trend(StatTrend::Up | Down | Flat)` 给出趋势色与读屏文字（上升取 `Success`、下降取 `Danger`、持平取中性的 `Color::Default`），`trend_inverse` 用于成本这类越低越好的指标；`loading(true)` 渲染带 `aria-busy` 的骨架；`Stat::countdown(label, deadline)` 只交截止时刻，与 `updated_at` 同为 `SystemTime`，渲染成带 `datetime` 与 `role="timer"` 的 `<time>`，并写 `x-data="kxedCountdown()"` 与 `data-kxed-deadline`、`data-kxed-format`、`data-kxed-finish`；runtime 按 `countdown_format`（`D`、`HH`、`mm`、`ss`）逐秒显示剩余时间，`countdown_finish(action)` 到点时发一次 action。sdui 不再自带计时脚本。

`ChartWidget` 支持 `Bar`、`Line`、`Area`、`Doughnut` 四种图形，`labels` 给 x 轴刻度（超过 8 个按等距抽稀），y 轴写最小与最大刻度，最大刻度带一条虚线网格；图例在图形下方居中，色块取序列色、文字保持 muted，`without_legend()` 关掉图例。没有任何有限取值时渲染 `.kxed-chart-empty` 说明（`empty_message`）而不是一张空 SVG，说明占住图形的高度，数据到达后卡片不跳动。非有限与超量级取值不参与定界，写进属性的坐标一律经 `svg_number` 夹成有限小数，`NaN` 与 `Infinity` 不会进入 `viewBox`、`points` 或 `d`。

```rust
use kxed_livecell_sdui::{ChartKind, ChartSeries, ChartWidget, Color, Stat, StatWidget, Widgets};

# fn summary(trend: &[f64]) -> Widgets {
Widgets::make()
    .widget(
        StatWidget::make()
            .heading("Order summary")
            .column_span(2u8)
            .stat(Stat::number("Revenue", 1380.0).currency("$").color(Color::Success).chart(trend.to_vec())),
    )
    .widget(
        ChartWidget::make(ChartKind::Line)
            .heading("Revenue trend")
            .labels(["D1", "D2", "D3"])
            .series(ChartSeries::new("Revenue", trend.to_vec()).color(Color::Primary)),
    )
# }
```

每块卡片各自交代数据状态，一块取数失败时其余卡片照常显示读数：`state(ViewState)` 缺省 `Ready`，其余状态保留标题与页脚，body 换成一句说明并在卡片上写 `data-state`，`Loading` 是带 `aria-busy` 与 `role="status"` 的「加载中」，`Empty` 是「暂无数据」（与真实的 0 区分），`Error(message)` 是 `role="alert"` 的失败说明（`message` 为空时取通用文案），`Forbidden` 与 `NotFound` 各一句。

`updated_at(time)` 收取数时刻 `SystemTime`，页脚写「更新于」加一个 `<time datetime="2026-10-19T10:42Z" data-livecell-local-time="datetime">`：服务端文本是到分钟的 UTC（`2026-10-19 10:42 UTC`），browser runtime 按查看者的时区改写成同形的本地时间，与 `DateColumn::viewer_time_zone` 同一机制，脚本未执行时保留 UTC 文本；产品要按固定的业务时区写时间时，把文本放进 `footer(..)`；`stale(true)` 表示显示的是上一次的读数（数据源超时、缓存过期），卡片带 `data-kxed-stale`，页脚改为警告色的「数据可能已过期」。

`state`、`updated_at` 与 `stale` 求值后是一份 `WidgetStatus`（`WidgetChrome::status`）；由宿主页面裁决状态时，包装 widget 的 `Widget::status` 返回 `Some(WidgetStatus)`，`render_widget` 用它取代外壳的声明，被包装的 widget 不必知道状态从哪来，Fly 的 [仪表盘页](FLY.md#仪表盘) 就是这样把每块卡片的取数结果写进外壳。宿主给的 `WidgetStatus::with_retry(action, arguments)` 在 `Error` 状态的说明后放一个 `sdui-retry`「重试」按钮，发出这个动作与实参；其余状态不放。

自定义 widget 持有一个 `WidgetChrome` 并实现 `Widget` 的 `chrome()` 与 `body()`，`widget_chrome_builders!` 生成与内置 widget 一致的外壳 builder。序列颜色缺省按序号循环取 12 个 Mantine 命名色：blue、cyan、teal、green、lime、yellow、orange、red、pink、grape、violet、indigo，light 方案取 6 级，dark 方案取 8 级。显式颜色只接受 `Color` 语义色或过 `css_color` 白名单的字符串，被拒时退回按序号取色，记录内容不会写进 inline style。

`examples/livecell-foundation` 的 `/detail` 是可运行证据：一个 Infolist 渲染嵌套路径、数组与对象数组，一组 Widget 含统计卡加 `Bar` 与 `Line` 两种图表，营收走势取自记录里按天存的数据，刷新按钮重新读取订单快照后由 morph 替换有变化的部分。tooltip、`column_span` 与 `default` 也在这一页上。同一示例的 `/components` 一块卡片一种状态，渲染加载中、暂无数据、读取失败、无权、不存在与过期读数，浏览器回归逐块核对。

### 饼图、仪表盘与半圆进度

`ChartKind::Pie`（或 `ChartWidget::pie()`）是实心饼图，与 `Doughnut` 共用同一套扇区几何：每条序列是一片，大小取序列内正数之和，零值、负数与非有限取值不占位；总量为零或求和溢出时渲染 `empty_message`，不输出 SVG。每片带 SVG `<title>`，内容是「序列名: 数值 (占比)」，浏览器原生悬停提示与读屏都读它。`slice_labels(SliceLabels::Percent | Value)` 在扇区外侧写占比（一位小数）或原值，缺省 `Hidden`；占比低于 3% 的扇区不写标签。

`GaugeChart::make(value)` 是单值仪表卡片，与 `ChartWidget` 共用 `WidgetChrome` 外壳。`sweep(GaugeSweep::Half | ThreeQuarter)` 选择 180° 或 270° 表盘；`range(min, max)` 设定刻度，两端非有限或上界不大于下界时退回 `0..=100`；`unit` 跟在中心数值后面。

`threshold(from, color)` 从 `from` 起换色，直到下一段起点，非有限起点被丢弃，越界起点夹进刻度范围。`indicator(GaugeIndicator::Arc)` 用粗弧填到当前值，弧色取当前值所在区间的颜色（没有命中区间时取 `color`，默认 `Primary`），分段色画成外圈细边；`GaugeIndicator::Needle` 用分段色铺满表盘，指针指向当前值。角度与 `aria-valuenow` 用夹进范围的值，非有限值按下界处理；中心文字与 `aria-valuetext` 显示原值与单位。

根元素是 `role="meter"`，SVG 本身 `aria-hidden`。样式在 `plugins/livecell/sdui/assets/gauge.css`，随 `Html` 上浮。轨道与指针、中心数值的颜色写在内联 style 里，读主题变量 `--kxed-gauge-rail` 与 `--kxed-gauge-ink`（回退 `--kxed-subtle` 与 `--kxed-text`）；样式表另读 `--kxed-gauge-size`（SVG 最大宽度，缺省 16rem）、`--kxed-gauge-axis`（刻度文字色）、`--kxed-gauge-linecap`（弧线端点，缺省 `butt`）与 `--kxed-gauge-value-weight`。这些变量只在 `var()` 回退里给默认值，主题在祖先上声明即可覆盖。

`SemiCircleProgress::make(value)` 对标 Mantine SemiCircleProgress。百分比夹进 `0..=100`，非有限值按 0 处理；值为 0 时只画底轨。`orientation(SemiCircleOrientation::Up | Down)` 选择拱形或碗形，`right_to_left()` 从右端开始填充，`thickness` 夹在 `1..=25`（viewBox 宽 100），`width` 是 CSS 像素宽度，夹在 `40..=800`。`fill_color` 与 `empty_color` 取语义色。`text` 是可见文字，同时作为 `aria-valuetext`；缺省 `aria-valuetext` 为百分比。`label_position(SemiCircleLabelPosition::Bottom | Center)` 把文字放在直径一侧或半圆中部。根元素是 `role="progressbar"`，带 `aria-valuemin`、`aria-valuemax`、`aria-valuenow`。样式在 `plugins/livecell/sdui/assets/progress.css`，主题变量是 `--kxed-semi-circle-rail`（底轨，回退 `--kxed-subtle`，`empty_color` 优先）、`--kxed-semi-circle-label`（文字色，回退 `--kxed-text`）、`--kxed-semi-circle-linecap`（缺省 `butt`）与 `--kxed-semi-circle-label-weight`。

## 数据展示组件

以下组件与 Infolist 遵守同样的边界：render 同步，数据在 `mount`、event 或只读 `query` 里取好，组件自己不取数。

`List` 是 ProList 形态的记录列表，数据来源复用表格的 `RecordSource`。`ListState::new(name, source)` 持有查询、记录与 `LoadStatus`，组件在 `mount` 与 event 里调用 `read_location(path, query)` 再 `load().await`，URL 参数与同名 Table 同形，Navigate 与 Remount 因此回到同一页。分页默认是上一页、下一页与 `aria-current` 页码；`load_more()` 改成「加载更多」，已展开的页数写进 `<name>_more` 查询参数，最多 `MAX_MORE_PAGES` 页，重挂时一次取回。每条记录由 `avatar`、`title` 与 `url`、`description`、`content`、`extra`、`actions` 组成，`grid` 与 `grid_sm|md|lg` 按断点铺成卡片网格，`bordered` 画分隔线。`bulk_actions` 打开多选：勾选集合写在 field store 的 `$list.<name>.selected`，选中非空时批量动作渲染在 `ActionBar` 里，handler 用 `selection(store)` 读取、`clear_selection` 清空，重新取数后只保留仍在当前页的 key。加载中、空、错误与权限拒绝是四个互斥状态（`data-list-state` 依次是 `loading`、`empty`、`error`、`forbidden`）：`forbid(message)` 由组件在权限检查失败时调用，`allow()` 撤销，错误态保留已取回的记录并在可重试时给出重试链接，文案全部经 `ListTexts` 可替换。

页码越过最后一页时，`ListState::load` 按[表格](#表格)的同一规则退到最后一页再取一次，「加载更多」的进度随之收回到这一页；数据源返回的分页方式与查询不一致时，列表显示「列表无法加载，请联系管理员处理」，原因写进 `kxed::livecell` 的 warn 日志。

`Timeline` 渲染成带 `aria-label` 的 `<ol>`。`TimelineItem` 有标题、正文、`time` 与机器可读的 `datetime`、语义色与自定义圆点，`side` 在交替布局里固定某一项的一侧；`mode(TimelineMode::Left | Right | Alternate)` 决定布局，`reverse` 倒序，`pending(text)` 在末尾加一条 `aria-busy` 的进行中条目。`size(Size)` 调圆点边长、字号与条目间距，各档见[尺寸表](#尺寸体系)的时间线。

`JsonView` 把任意 `Value` 渲染成只读树：对象与数组是嵌套的 `<details>`，`expand_depth` 以内默认展开；每个节点带 `data-json-path`（`$.user.tags[3]`、`$["a b"]` 形式），旁边默认有复制路径按钮，`without_copy_paths()` 关掉；复制键常显，平时是 `--kxed-muted` 文字，悬停所在节点或聚焦时换 `--kxed-primary-text`，触屏上同样看得见。截断在服务端完成，`max_depth`、`max_items`、`max_string` 与总节点预算 `max_nodes` 任一触发都会写出说明，浏览器不会收到整个大对象。`render_json` 是底层函数，`JsonEntry` 把它用作 Infolist entry，`JsonColumn` 用作表格列，表格列默认只展开根节点并使用更小的预算。

`Kbd::make("K")` 与 `Kbd::keys(["Ctrl", "K"])` 渲染键位，组合键是嵌套 `<kbd>`。`Highlight::make(text).terms(...)` 与 `highlight(text, terms)` 按不区分大小写的匹配把命中片段包进 `<mark>`，匹配在转义之前按字符完成，不会切开实体。`Spoiler::make(key)` 把超过 `max_height` 的内容折起，只有内容真的溢出时才显示展开按钮，按钮带 `aria-expanded` 与 `aria-controls`。

### 展示组件

`Badge`、`Tag`、`Indicator`、`Divider`、`Code` 与 `NumberFormatter` 是无状态的纯展示组件，样式在 `plugins/livecell/sdui/assets/data-display.css`。

`Badge::make(text)` 对标 Mantine Badge，`color(Color)` 取语义色，`variant(BadgeVariant::Filled | Light | Outline | Dot)` 写进 `data-variant`，`size(Size)` 写进 `data-kxed-size`，高度是尺寸表里的 18、22、26px。`dot()` 是 `variant(BadgeVariant::Dot)` 的简写，对标 Ant `Badge status`：显示语义色圆点加文字。

`Tag::make(text)` 对标 Ant Tag，`color(Color)` 取语义色，`size(Size)` 写进 `data-kxed-size`，高度与 Badge 同为尺寸表里的 18、22、26px，外观复用 `kxed-tag` 标签（与 `TagsInput`、表格筛选、Cascader、TreeSelect 的已选项同一套样式）。不调用 `close_action` 时是纯展示；`close_action(action)` 加关闭按钮（与 `Alert::close_action` 同名），点击时以 `data-livecell-click` 回传该动作，`close_arguments(values)` 附带参数，wire 约定与 `Action`、`Button` 相同。`close_label` 覆盖关闭按钮的可访问名，默认 `Remove tag`。

`Indicator::make(content)` 对标 Mantine Indicator，在 `content` 角落叠一个语义色圆点或数字。`value(n)` 切到数字形态，超过 `max`（默认 99）显示 `<max>+`；取值为 0 时默认隐藏，`with_zero()` 强制显示。`position(IndicatorPosition::TopEnd | TopStart | BottomEnd | BottomStart)` 写进 `data-placement`。指示器本身 `aria-hidden`，`label(text)` 附加一段只供读屏的说明。

`Divider::make()` 是水平分隔线，`Divider::vertical()` 是垂直分隔线。水平分隔线可选 `label(text)` 与 `label_position(DividerLabelPosition::Left | Center | Right)`；垂直分隔线不渲染标签，与 Ant Design 一致，并带 `role="separator"` 与 `aria-orientation="vertical"`。

`Code::inline(text)` 渲染 `<code>`，`Code::block(text)` 渲染 `<pre><code>`，都不做语法高亮，`syntax(name)` 只把代码语法名写进块形态的 `data-language`。块形态的 `copyable()` 加复制按钮，复用 `ElementKind::COPY_BUTTON`，按钮带 `data-livecell-copy="<文本>"`，由 runtime 写入剪贴板，与 `CodeEntry` 相同。

`NumberFormatter::make(value)` 对标 Mantine NumberFormatter，纯服务端格式化，不依赖浏览器 locale。`precision(n)` 固定小数位并四舍五入，`group_separator`、`decimal_separator` 覆盖千分位与小数点（默认 `,` 与 `.`），`prefix`、`suffix` 附加前后缀，负号在前缀之后、数字之前；`currency(symbol)` 与 `NumberColumn::currency` 同签名同输出，负号在货币符号前。非有限数显示 `-`。`format_number(value, precision, group_separator, decimal_separator)` 是同一份逻辑，供表格列与 Infolist entry 直接调用。

### Card

`Card` 是内容卡片容器，对标 Ant Design Card 与 Mantine Card：标题、extra 操作区、封面图、正文子 schema、底部操作与加载骨架共用一套外壳。默认是 Mantine Card 的白底、描边、xs 阴影与 md 圆角，`bordered()` 去掉阴影只留描边，`hoverable()` 悬停时把阴影抬到 md。`loading(closure<bool>)` 为真时正文换成 `Skeleton`，标题、封面与 extra 不受影响。extra 总在头部行尾，只写 `extra` 不写标题时同样贴头部右端的内边距，从右到左书写时贴左端。`size(Size)` 调头部高度、标题字号与内边距，信息密集的仪表盘取 sm，各档见[尺寸表](#尺寸体系)的卡片。`CardSection` 对应 Mantine 的 `Card.Section`：默认用负外边距贴满卡片宽度，`inherit_padding()` 保留内边距，`bordered()` 在上下加分隔线。

```rust
use kxed_livecell_sdui::{Card, CardSection, Schema, TextInput};
# use kxed_livecell_sdui::{Button, Html};

# fn order_card(view_all_link: Html, cover_image_html: Html, details_schema: Schema, save_button: Button) -> Card {
Card::make()
    .title("Order #42")
    .extra(view_all_link)
    .cover(cover_image_html)
    .schema(Schema::new().component(TextInput::make("note")))
    .child(CardSection::make().bordered().schema(details_schema).render())
    .footer(Schema::new().component(save_button))
    .bordered()
# }
```

### Avatar 与 Image

`Avatar`、`AvatarGroup` 与 `Image` 对标 Mantine Avatar 与 Image。图片失败回退只靠 runtime 的 `data-livecell-hide-broken` 与 CSS：失败的 `<img>` 与首字母或占位图形叠在同一个 grid 单元格里，runtime 只隐藏失败的 `<img>`，runtime 加载前已失败的图片也处理。不用 HTML `onerror`，`script-src 'self'` 会拦下内联事件属性。`src` 一律经 `is_safe_href` 白名单校验，被拒绝（含 `javascript:`）或缺失时不渲染 `<img>`。

`Avatar::make(name)` 用 `name` 作为首字母、默认 `alt` 与取色哈希的来源，`src(...)` 设置图片。`size(Size)` 写成 `data-kxed-size`（`Md` 不写），`square()` 切换方形。首字母背景色按名字的稳定哈希落进固定语义色候选表，空名字退回中性灰，`color(Color)` 显式覆盖。`AvatarGroup` 堆叠一组 `Avatar`，超出 `max` 的部分折成 `+k` 徽标，徽标的 `title` 与 `aria-label` 列出被折叠的名字。

`Image::make(src, alt)` 的 `alt` 必填。`fit(ImageFit)` 对齐 CSS `object-fit`，`dimensions(width, height)` 同时写进 HTML 属性避免跳版，`radius(...)` 只放行「数字加单位」的 CSS 长度，`rounded()` 与 `circle()` 是固定写法。`caption(...)` 包进 `<figure>` 加 `<figcaption>`。`src` 缺失、被拒或加载失败时显示 `fallback(...)`，缺省是占位图形，图片带 `loading="lazy"`。

```rust
use kxed_livecell_sdui::{Avatar, AvatarGroup, Image, ImageFit, Size};

# struct Member { name: String, avatar_url: String }
# struct Product { name: String, cover_url: String }
# fn media(members: &[Member], product: &Product) {
AvatarGroup::make()
    .avatars(members.iter().map(|member| Avatar::make(member.name.clone()).src(member.avatar_url.clone()).size(Size::Lg)))
    .max(5);

Image::make(product.cover_url.clone(), product.name.clone()).fit(ImageFit::Cover).dimensions(320, 200).rounded().caption(product.name.clone());
# }
```

### 分页

`Pagination` 是独立的分页组件，语义对齐 Mantine Pagination 与 Ant Design Pagination，用于 Table 与 List 之外自行取数的场景。状态在服务端 `PaginationState` 里：`PaginationState::new(name)` 建状态，`with_per_page`、`per_page_options`、`with_total`、`with_page` 与 `disable` 是构造项。组件在 mount 或 event 里取数，用 `offset()` 与 `per_page()` 查询，再用 `set_total(count)` 交回总条数。当前页超出新的总页数时，`set_total` 把页码退到最后一页并返回 `true`，组件要按新页码重新取数。

<!-- 不编译：三段分别写在 `mount`、`event` 与 `render` 方法体里，引用 `ctx`、`service` 与所在组件的 `self.pager` -->
```rust,ignore
let mut pager = PaginationState::new("orders").with_per_page(20).per_page_options([10, 20, 50]).with_url();
pager.read_location(ctx.path(), ctx.query());
let page = service.orders(&viewer, pager.offset(), pager.per_page()).await?;
pager.set_total(page.total);

// event 里：
if self.pager.handle(&event, ctx).is_changed() && !self.pager.uses_url() {
    self.reload().await;
}

// render 里：
ctx.render(Pagination::make(&self.pager).with_edges().with_total_count())
```

页码按钮是结构化调用 `$pagination.<name>.$page`，参数是 `[页码]`；条数下拉写 `field:$pagination.<name>.per_page`，直接写 `field:$pagination.<name>.page` 同样被接受。`PaginationState::apply` 按应用时的总页数钳制页码，返回 `PaginationEvent::Ignored`、`Unchanged` 或 `Changed`。不在 `per_page_options` 里的条数被拒绝；没有声明可选项时接受 `1..=MAX_PER_PAGE`。切换条数时保留当前页，超出新的总页数时退到最后一页，与 Ant Design 一致。`handle` 在 `apply` 之后把规范后的页码与条数写回 `$pagination.<name>.page|per_page`。`disable()` 与 `set_disabled` 同时关闭渲染出的动作和服务端的事件应用，禁用期间事件一律返回 `Unchanged`。

`with_url()` 把页码与条数写进 `<name>_page` 与 `<name>_per_page` 查询参数，第 1 页与默认条数不写，其余查询键原样保留。`read_location(path, query)` 从地址重建状态，非数字或不在可选项里的取值回到默认值。URL 模式下页码是 `data-livecell-navigate` 链接；条数变化时 `handle` 导航到新地址，数据在新地址的 mount 里取。事件模式没有地址，状态只在持有 page 的进程内存里，换进程重挂后回到第 1 页；需要跨 Navigate 与 Remount 保持页码时使用 URL 模式。同页的 Table、List 与 Pagination 不能同名，否则 URL 键会冲突。

页码序列由 `page_items(current, total, siblings, boundaries)` 计算，算法与 Mantine `usePagination` 相同。总页数不超过 `2 * siblings + 2 * boundaries + 3` 时列出全部页码，否则首尾各留 `boundaries` 页，当前页两侧各留 `siblings` 页，其余折叠成省略号。序列长度固定，翻页时按钮位置不移动，省略号至少代表两页。组件的 `siblings` 与 `boundaries` 缺省为 1，上限是 `MAX_PAGE_SIBLINGS`。

外观由以下构造项控制：

- `with_edges()`：增加首页与末页按钮。
- `without_controls()`：去掉上一页与下一页按钮。
- `simple()`：只显示上一页、「当前页 / 总页数」与下一页。
- `with_total_count()` 或 `total_text(closure)`：显示总数文案。组件上的开关不与 `PaginationState::with_total(n)` 同名，后者写入总条数。闭包的求值根是 `{"total", "start", "end", "page", "pages"}`。
- `without_size_changer()`：去掉条数下拉。
- `hidden_on_single_page()`：只有一页时不渲染。
- `size(Size)`：写 `data-kxed-size`，`Md` 不写；表格与列表的分页条固定取 `Sm`。

无障碍结构：外层是带 `aria-label` 的 `<nav>`，文案由 `label` 设置。页码按钮的可访问名称是 `PaginationTexts::page` 前缀加页码，当前页带 `aria-current="page"` 且不带动作。在边界上无处可去的首页、上一页、下一页与末页渲染成 disabled 按钮。省略号带 `aria-hidden`。全部文案经 `PaginationTexts` 替换，样式在 `plugins/livecell/sdui/assets/pagination.css`，主题槽位是 `PAGINATION` 与 `PAGINATION_ITEM`。

### 折叠、页签与步骤

`Collapse::make(name)` 是一组 `<details>` 面板，每个 `CollapsePanel` 有标题、`schema` 或 `content`、标题行末端的 `extra` 与 `disabled`。展开状态写在 field store 的 `$collapse.<name>.<panel>`，因此随 page 状态保存与重挂；`open(keys)` 给出 store 里还没有记录时的默认值，应用把用户偏好存进自己的数据后从这里交回。`accordion()` 让同组面板互斥：浏览器用同名 `<details name>` 与切换脚本保证只开一个，服务端 `open_panels` 也只取第一个。`live()` 让每次开合回传组件，`change(event)` 把事件解析成 `CollapseChange`；`ghost()` 与 `borderless()` 是两种无外框外观；`size(Size)` 调标题行与额外操作区的档位，面板正文不变档，各档见[尺寸表](#尺寸体系)的折叠面板标题行。禁用面板不读 store，标题带 `aria-disabled` 且不能切换。

`Tabs` 在原有 Alpine 局部状态与 `persist_tab` URL 状态之外，支持 `card()`、`editable_card(close_action)` 与 `add_action(action)`、`placement(TabPlacement::Top | Bottom | Start | End)`、页签条另一端的 `extra` 与页签档位 `size(Size)`，档位只写在 tablist 上，面板正文不变档。页签条支持方向键、Home 与 End 移动焦点，纵向位置带 `aria-orientation="vertical"`；这些按键由 tablist 上的 `data-livecell-tabs` 委托处理，不写 Alpine 表达式。可编辑卡片的关闭按钮与页签是兄弟节点，tablist 只允许页签作子节点，关闭按钮因此带 `aria-hidden="true"` 且不进 Tab 顺序；点击或在带 `aria-keyshortcuts="Delete"` 的页签上按 Delete 发出 `close_action`，参数是页签 slug；页签集合由服务端持有，增删在组件的 `event` 里完成。外观对齐 Mantine Tabs：默认形态是 2px 底线，当前页签换成主色线；`card()` 对应 outline variant，选中页签三边描框并与下方内容相连。样式在 `plugins/livecell/sdui/assets/tabs.css`，任何形态都随组件交付。

`Wizard` 的每一步带 `StepStatus`：当前步之前是 `Finish`，之后是 `Wait`，当前步是 `Process`，被校验拦下时是 `Error`；`Step::status` 可以覆盖，例如服务端判定某一步的异步处理失败。状态写成 `kxed-wizard-step-<status>` class，并附带一段读屏文字，文案由 `status_label` 替换。`vertical()` 把步骤条竖排在面板一侧，`size(Size)` 写在步骤条 `kxed-wizard-list` 的 `data-kxed-size` 上，xs 与 sm 收紧序号与字号、lg 放大，各步面板里的控件不跟着变，`variant(StepsVariant::Dot | Navigation)` 切换为点状或导航式外观；没有图标的步骤显示序号。步骤之间有连线，前一步完成后连线变为主色，竖排时连线位于序号下方；`Finish` 与 `Error` 的序号是实心主色与危险色，`Process` 是主色描边，`Wait` 是灰底。上一步按钮是 `Color::Default` 描边按钮，下一步是主色实心按钮。样式在 `plugins/livecell/sdui/assets/wizard.css`。

## 树与 TreeSelect

`Tree` 是通用树组件，`TreeSelect` 是以树为下拉面板的选择字段。两者的数据与交互状态都在服务端 `TreeState` 里，浏览器只移动键盘焦点和报告拖拽手势。

`TreeNode` 是服务端给出的节点：`id`、`label`、可选 `icon`（`Html`）、`disabled`、`leaf()` 与 `children(...)`。`lazy()` 声明子节点尚未取回。`TreeState::new(name, nodes)` 建状态，树名是 store 命名空间 `$tree.<名>` 与动作前缀，纯数字树名写成 `$tree._<名>`。重复 id 只保留第一次出现的节点。

<!-- 不编译：`event` 与 `render` 是 `LiveComponent` 的方法，引用所在组件的 `self.files`、`self.service` 与应用的 service -->
```rust,ignore
let files = TreeState::new("files", roots)
    .checkable()
    .draggable()
    .default_expanded(["docs"])
    .loader(tree_loader(|parent, viewer| async move { service.children(&parent, &viewer).await }));

async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
    if let TreeEvent::Move(proposal) = self.files.handle(&event, ctx).await {
        if self.service.move_node(&proposal).await.is_ok() && self.files.apply_move(&proposal) {
            self.files.sync(ctx);
        }
    }
    Ok(())
}

fn render(&self, ctx: RenderCtx<'_>) -> Html {
    ctx.render(Tree::make(&self.files).label("Files").searchable().with_lines())
}
```

交互是结构化 call，目标是 `$tree.<名>.$toggle`、`$expand`、`$collapse`、`$select`、`$check` 与 `$move`。前五个的参数是 `[id]`，`$move` 的参数是 `[被拖 id, 目标 id, "before"|"after"|"inside"]`。它们不是 `$field.*`，runtime 原样交给组件。`TreeState::handle` 在应用时对当前状态求值：节点不存在、被禁用或能力未开启时返回 `TreeEvent::Unchanged`，目标不属于本树时返回 `Ignored`。

展开状态由服务端持有。`default_expand_all` 展开已取回的全部父节点，`default_expanded` 指定展开项。展开一个 `lazy()` 节点时，`handle` 在 event 里等待 `TreeLoader::load(parent, viewer)`（自己实现时写 `async fn load`，`TreeState::loader` 收任何实现），render 只读已取回的节点，仍是同步的。`viewer` 是本次事件的可信身份，loader 据此表达租户与行级条件。取数失败时 `TreeError` 的文案显示在该节点下方的 `role="alert"` 里，节点保持折叠，再次展开即重试。已取回的子节点不重复取数。

选择默认单选，`multiple()` 改为多选切换，`TreeState::without_selection()` 关闭选择。单选的树再点一次已选节点会取消选择。`checkable()` 打开勾选，父子联动与半选的算法与 Ant Design `conductCheck` 同义：先把勾选传到全部可用后代，再自底向上汇总。禁用节点既不被传到，也不参与汇总。`check_strictly()` 让父子互不影响，也没有半选。`conduct(nodes, ids)` 是同一算法的公开入口，返回 `TreeCheckState { checked, half }`。

搜索框写 `field:$tree.<名>.search`，过滤在服务端按已取回的节点做，大小写不敏感。命中节点与它的祖先保留，祖先在渲染时自动展开，不改动用户的展开集合。命中节点之下的子树按用户的展开状态显示，命中片段包进 `<mark class="kxed-tree-mark">`。搜索词上限 256 个字符。

拖拽由 `draggable()` 打开。浏览器报告落点，`TreeState::validate_move` 复核两个节点都存在、被拖节点可用、目标不在被拖节点的子树里。`inside` 还要求目标不是声明的叶子，且子节点已取回。复核通过时 `handle` 返回 `TreeEvent::Move(TreeMove)`，状态不变。应用经 service 持久化成功后调用 `apply_move`，它按当前树再复核一次，然后调用 `sync(ctx)` 写回 store。

每次被本树接下的事件之后，展开、选择与勾选集合写回 `$tree.<名>.expanded|selected|checked`，顺序按树的先序。浏览器直接写这些路径时，只保留树里存在的 id，再按单选、多选与勾选规则规范化，然后写回规范后的集合。重挂后的新实例在第一次渲染或处理事件时从 store 读回这些集合与搜索词。懒加载取回的子节点只在持有 page 的进程内存里；换进程重挂后，这类节点显示为折叠，展开时重新取数。

渲染只输出已展开节点的子树，DOM 规模随展开范围增长，不随节点总数增长。无障碍结构如下：

- 列表是 `role="tree"`，多选或勾选时带 `aria-multiselectable`，`label(...)` 写 `aria-label`。
- 节点是 `role="treeitem"`，带 `aria-level`、`aria-setsize`、`aria-posinset`。
- 可展开节点带 `aria-expanded`，可选择时带 `aria-selected`，可勾选时带 `aria-checked`（半选为 `mixed`），禁用节点带 `aria-disabled`。
- 子节点在 `role="group"` 里。
- 只有一个 treeitem 的 `tabindex` 是 0：最近操作的节点，其次第一个已选或已勾选且在页面上的节点，否则第一个根节点。

展开钮、勾选框与文案是不可聚焦的 span，点击走 livecell call。browser runtime 的 `kxed:tree` 扩展处理键盘：上下键、Home 与 End 在可见节点之间移动焦点，右键展开或进入第一个子节点，左键折叠或回到父节点，Enter 选择，Space 勾选。拖拽时它按行高上下四分之一判定 `before` 与 `after`，中间一半判定 `inside`。`with_lines()` 画连接线，`without_icon()` 隐藏图标，没有节点或搜索无命中时渲染 `role="status"` 提示，文案用 `empty_message` 与 `no_match_message` 设置。

`TreeSelect::make(name, &state)` 是字段，走 `Field` 的值存储、校验、disabled、readonly 与错误外壳。`TreeState` 的 `multiple` 与 `checkable` 决定单选、多选或勾选多选。单选的值是字符串，清空时是 `null`；多选与勾选是数组。字段值是唯一真源，树的选择与勾选每次从字段值读回，字段值缺席时取 `TreeState` 的默认选择。勾选多选的 `show_checked_strategy(ShowChecked)` 决定值里放哪些节点，缺省 `All`：`All` 放全部勾选节点，`Parent` 在父节点全选时只放父节点，`Child` 只放没有可用子节点的节点。禁用节点不参与联动，已勾选的禁用节点和禁用父节点下的勾选节点在三档下都保留，折叠后的值经联动总能还原成同一组勾选。`ShowChecked` 与多选 `Cascader` 共用同一套算法，对应 Ant Design 的 `SHOW_ALL`、`SHOW_PARENT`、`SHOW_CHILD`。多选与勾选多选的已选项和 Cascader 一样排在触发器之外，是 `kxed-tag` 标签加可 Tab 聚焦的移除键（`kxed-tag-close`），标签随字段档位；用移除键移除后焦点回到触发器，聚焦触发器按 Backspace 移除最后一个可移除的已选项。

<!-- 不编译：最后一行写在 `event` 方法体里，引用所在组件的 `self.tree`、`event` 与 `ctx` -->
```rust,ignore
fn regions(state: &TreeState) -> TreeSelect {
    TreeSelect::make("region", state).label("Region").searchable().show_checked_strategy(ShowChecked::Parent)
}

// event 里：
regions(&self.tree).handle(&mut self.tree, &event, ctx).await;
```

触发器与 `Cascader`、`Autocomplete` 共用 `kxed-picker-root` 外壳：外框、按档位的高度与字号、聚焦时的主色边框、校验失败时的危险色边框和禁用底色都与同一行的输入框一致，应用不必补样式。

字段值只由服务端写入。`TreeSelect::handle` 先按字段的 `visible`、`disabled` 与 `readonly` 复核可编辑性，不可编辑时本字段与所属树的全部事件都不改变状态。可编辑时，选择与勾选经 `TreeState` 计算，只接受树里存在的 id，再写回字段路径。浏览器直接写 `field:<字段名>` 的值同样被过滤成存在的 id 后写回。`make` 另外登记一条 key 为 `tree_select` 的规则：值里含有树里不存在的 id、非 id 形状的元素，或单选字段收到数组时，`Validator` 报错。规则按构造时的树判定，懒加载取回的节点在下一次构造时进入可接受集合。

触发器是 `role="combobox"`，带 `aria-haspopup="tree"` 与 `aria-controls`。面板的开合是 Alpine 本地状态，Escape 与点击外部关闭，单选选中后收起。多选与勾选的已选项渲染成标签，标签上的移除键发 `$select` 或 `$check`。disabled 与 readonly 时不渲染面板，也不输出任何动作。

## 校验与提交面

一条 `Rule` 同时回答三件事：映射成哪些 HTML 约束属性、服务端怎么判定、失败说什么。规则写在字段旁边，浏览器提示与服务端结论因此不会分叉。

```rust
# use kxed_livecell_sdui::*;
# fn email() -> TextInput {
TextInput::make("email")
    .label("Email")
    .rule(Rule::required())
    .rule(Rule::email())
    .live()
# }
```

内置规则共 28 条：`required`、`required_if_equals`、`required_unless_equals`、`min_length`、`max_length`、`size`、`min_value`、`max_value`、`between`、`multiple_of`、`email`、`url`、`regex`、`alpha`、`alpha_num`、`alpha_dash`、`numeric`、`integer`、`starts_with`、`ends_with`、`in_values`、`not_in`、`confirmed`、`same`、`different`、`accepted`、`declined`，以及 `custom` 与 `custom_with_key`。

映射到控件的属性只有 `minlength`、`maxlength`、`min`、`max`、`pattern`、`step` 与 `inputmode`。`required` 与 `aria-required` 由 `requires_value(ctx)` 单独判定，因此 `required_if_equals` 这类条件规则也能在 render 时点亮必填。`type` 不由规则写入：同一条规则可能挂在 textarea 或 select 上，改 `type` 会毁掉控件。组件自己声明的同名属性只在规则没有声明时才写默认值，`NumberInput` 因此不会用 `step="any"` 盖掉 `Rule::integer()` 的 `step="1"`。

空值只触发 `required` 家族、`accepted`、`declined` 与 `custom`；其余规则对空值放行，可选字段留空不会误报格式错误。空值判定是缺席、`null`、只含空白的字符串、空数组与空对象，`false` 与 `0` 不算空。

文案默认是英文并带 `:attribute` 占位，例如 `The :attribute field is required`；校验文案是输入框下的单句，中英文都不带句号，中文的 `:attribute` 与前后文字之间不留空格（`:attribute不能为空`），数字与取值两侧保留空格。占位取 `validation_attribute`，缺省取 label，再缺省取字段名。整条覆盖用 `Rule::message(...)`，按规则 key 覆盖用 `Field::validation_message(key, ...)`，key 就是 `Rule::key()` 的返回值。

`Rule::regex(pattern, description)` 实现的是 HTML `pattern` 属性语义的整串匹配，支持字面量、`.`、字符类与范围、`\d \D \w \W \s \S`、`(...)` 与 `(?:...)` 分组、选择 `|`，以及 `* + ? {n} {n,} {n,m}` 与懒惰后缀。服务端先按浏览器 `v` flag 的语法解析，再翻译给 `regex` crate 以线性时间判定；`v` flag 拒绝的写法（字符类里未转义的 `( ) [ ] { } / - \ |`、双写保留标点、非语法字符的转义、给锚点加量词）服务端同样拒绝，因为浏览器遇到非法 pattern 会静默忽略整条约束。`.` 不匹配 `\n \r    `，`\s` 与 JavaScript 同义，`\d \w` 只含 ASCII。lookahead、lookbehind、反向引用与 `\b` 不在支持范围内，遇到它们一律判不通过。三条 fail-closed 上限是 pattern 最长 512 字符、被判定文本最长 4096 字符、编译后的自动机最大 256 KiB；解析失败或超限同样判不通过。`alpha`、`alpha_num`、`alpha_dash` 与 HTML `pattern` 共用同一份匹配器，两侧结论一致。

批量入口是 `Validator`。handler 在写库之前把一组字段与当前 field store 交给它：

<!-- 不编译：写在 `event` 方法体里，引用应用的 `contact` 模块、所在组件的 `self.form` 与 `ctx` -->
```rust,ignore
if !contact::validator().report(&self.form, ctx) {
    return Ok(());
}
```

`report` 产出与 `ClosureCtx::validation_error` 同形的 `BTreeMap<String, Vec<String>>`，逐条写进 `EventCtx::add_error`，与手写 `add_error` 走同一条回传通道。只要结果不要副作用时用 `run`、`run_as`、`run_in` 或 `is_valid`。

字段集合有两种来源。`Validator::new().field(&x)` 逐个列出字段；`Validator::from_schema(schema)` 从表单派生，判定时按当前取值把 schema 收集渲染一遍（HTML 丢弃），取回渲染中经过 `Field::prepare`、`bind`、`bind_bool` 或 `bind_values` 的全部字段，非当前页签、折叠面板与 `Repeater`、`Builder` 条目里的字段都在内；`Wizard` 在收集渲染时渲染全部步骤，正常渲染仍只渲染当前步。不可见容器（`visible(false)` 的 `Group`、`FusedGroup`、`Collapse` 面板与容器字段）下的字段不校验。名字以 `$` 开头的框架命名空间字段（modal、表格状态）不在派生范围内。`.child(Html)` 里预先渲染好的字段没有经过这次渲染，也不在派生范围内，需要时用 `.field(&x)` 补上。两种来源可以组合：`.field(&x)` 追加字段或替换同名派生字段的声明，`.without("name")` 去掉一个字段及其子字段，`.schema(...)` 再追加一份派生来源。

提交面由 `Dehydrate` 与 `Dehydrator` 表达。声明式管线先按 `sanitize_html` 字段清洗 HTML（`RichText` 默认打开），再跑 `trim`、`strip_characters`、`transform`，作者闭包 `dehydrate_state_using` 后跑且能从 `ctx.state()` 读到管线结果。`Dehydrator::from_schema(schema)` 是白名单模式：提交面从空对象开始，只写入留在提交面上的字段，disabled 字段、readonly 字段、不可见字段与浏览器写入的表单外键都不出现；store 里缺席且转换结果为 `null` 的字段不写；容器字段按自身取值写入，再逐条应用子字段声明。只用 `.field(&x)` 构造的 `Dehydrator` 逐字段改写而不是重建 store，因此 table state 这类非字段条目原样保留。两种模式下被排除的字段整条路径消失，数组下标越界时直接放弃而不替 store 扩容。

集合字段与标量字段用同一条取值规则：field store 与组件 state 的合并视图里已有该路径的数组时以它为准，`TagsInput::tags`/`values`、`KeyValue::entries`、`Repeater::items` 与 `Builder::blocks` 的声明值只是 default。可见的集合字段在渲染时把渲染方式登记给 runtime（按视图或按声明值，见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)），第一次 `$field.*` 或下标写入之前 runtime 据此在 store 里建立数组，删除第一个声明项因此只删掉这一项。`Repeater` 与 `Builder` 的条目 key 取 `id`，其次 `key`（字符串或整数），缺席时退回下标，与 runtime 引用条目的身份同一规则；从 store 重建条目时按 key 对回声明项，沿用其 schema 与标题。`FormState::current(context.fields())` 与 `submit` 取 `FieldView::merge`：runtime 的 field store 按渲染的同一规则叠在装载值上，再补上按声明值展示的集合，因此同一条消息里 runtime 消费的 `$field.*`、声明值物化、重挂回放以及用户没动过的声明值集合都进入提交面。

选项类字段 `Select`、`ToggleButtons` 与 `CheckboxList` 的已选值经 `Field::bind_values` 取得，遵守 `Field::bind` 的同一合同：合并视图里该字段已有取值（字符串、数字、布尔或它们的数组，空数组表示清空）时以它为准，`value`/`values` 只是 default。标量字段走 `bind`，`Checkbox` 与 `Toggle` 走 `bind_bool`；自定义字段读取声明值时同样只经这三个入口。

`Repeater` 与 `Builder` 的复制按钮发 `$field.duplicate [name, index, identity]`，按钮不带条目值；runtime 在应用时复制该条目的当前值，只保留渲染时登记的子字段：条目里页面可见渲染过的字段（`Builder` 另带 `kind`），装载记录里未渲染的键不写进 HTML，也不复制进新条目。路径在条目的正常渲染中顺带记录，不另做一遍渲染；以预览形态展示的块没有渲染表单字段，复制出的新块只带 `kind`。自定义新增动作仍收到 `[index, key]`（`Builder` 为 `[index, key, kind]`），由组件自己找回记录。

`format_state_using` 与 `after_state_hydrated` 是水合钩子。取值路径固定为 raw -> `after_state_hydrated` -> state，再 state -> `format_state` -> 渲染文本，无论值来自 field store 还是 `value(...)` 声明的 default 都生效。`bind_bool` 同样跑状态钩子，但 checkbox 没有展示文本，`format_state` 在这条路径上没有落点。

`required` 与星号是两件事：`required` 决定 HTML `required` 与判定，`mark_as_required` 只决定 label 星号。`mark_as_required` 未显式设置时跟随解析后的必填状态，全员必填的表单因此可以整体关掉星号。

字段外壳总是渲染 `<label id="{name}-label" for="{name}">`，控件因此总有可访问名称。未声明 `label` 时文字由字段名推导（`first_name` -> `First name`，与 infolist entry、表格列同一规则）并带 `kxed-sr-only` 视觉隐藏；`label("")` 表示不要 label，`Placeholder` 默认如此。`<label for>` 管不到的控件改用 `aria-labelledby` 指向该 id：可搜索 `Select` 的 `role="listbox"` 面板与 `RichText` 的 `<trix-editor>`；没有 label 时退回字段称呼作 `aria-label`。`CodeEditor` 的高亮层带 `aria-hidden="true"` 与 `tabindex="-1"`，Prism 不会再给它补 `tabindex="0"`。

服务端边界必须记住：

- disabled 与 readonly（含 `disabled_if`、`readonly_if` 求值为真）是同一种运行期语义：字段外壳渲染时向 runtime 登记为锁定，浏览器发来的、落在这个字段路径上或其下的 `field:` 与 `$field.*` 写入按 `FieldApply::Dropped` 丢弃，store 不变，devtools 去掉 `disabled` 或 `readonly` 属性再改值、改用带前导零的下标或在同一条消息里先排序再按新位置写，同样不落地，规则见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)。handler 经 `EventCtx::write_field` 的写入不受约束，只读的派生字段由服务端这样改写。两者的区别在控件与外观上：disabled 字段不带 `data-livecell-restore` 与 `data-livecell-bind`，外观取三个 disabled token；readonly 字段的控件仍可聚焦、可选中复制，外框底色取 `--kxed-readonly`，选择类控件例外，规则见[交互状态](#交互状态)。两者的 `Field::dehydrated` 都默认返回 `None`，不进提交面；显式 `.saved(true)` 后值照常提交，提交的是渲染时的取值，service 仍要按记录原值复核。
- `KeyValue::without_key_editing()` 与 `FileUpload::without_delete_button()` 只影响渲染，字段本身不锁定，键与描述符照常写入与提交，提交面里没有可信原值，不允许改动的键或附件由 service 按记录原值复核。
- `FileUpload::direct()` 只改字节的去向：浏览器把文件直接 PUT 进对象存储。字段渲染成可用选择框时向 runtime 登记为直传，host 只为登记过的字段签发直传授权，禁用、只读或隐藏时不登记。回报后拿到的描述符与中转上传同形，字段仍要挂 `verify_token(uploads.verifier())`；描述符的 `size` 与 `content_type` 取自回报时服务端核对的大小与判定的类型，写回字段后与中转上传一样是客户端可写的值。宿主要提供能签名的 `ObjectStoreUploads`，见 [Livecell 的直传对象存储](LIVECELL.md#直传对象存储)。
- `visible` 求值为假的字段不参与 `Validator` 判定，`Field::dehydrated` 也默认返回 `None`：错误无处显示，切换条件之前留下的旧值不进提交面。`.saved(true)` 同样可以保留它。
- `Repeater` 与 `Builder` 交给 `Validator` 或 `Dehydrator` 时，服务端按 store 里的条目做一次收集渲染，把子字段展开成 `lines.0.qty` 这类限定名，逐条执行 required、规则、disabled 与 visible。`block_previews` 下同样按表单展开，因为预览只改变展示。被排除的容器连同全部子字段一起离开提交面。
- 组合字段的 `disabled` 与 `readonly` 整体传递，与 Filament 和 Ant Form 一致：`Repeater`、`KeyValue`、`Builder`、`FileUpload` 与 `TagsInput` 求值为禁用或只读时不渲染新增、删除、排序、复制、block picker 与移除键，`Repeater` 与 `Builder` 条目里的子字段一律按 disabled 渲染，`FileUpload` 的文件选择框同时禁用，下载与打开照常。锁定登记与普通字段相同，整个组合字段路径下的写入都不落地；条目里随外层锁定的子字段由外层路径覆盖，不再逐条登记。可编辑的外层 Repeater 里按条目锁定的子集合，外层对该条目的整值写入同样丢弃，外层的新增、删除与排序照常。
- 表格的选中集合只取当前页记录里存在的 key，去重后最多 `MAX_PER_PAGE` 个；浏览器写进 `$table.<表>.selected` 的其他 key 被丢弃。
- 表格的选中集合在查询变化时失效。`TableState::apply_event` 判定结果集变化后置位 `selection_stale`，`TableState::selected` 与 `wire::selected` 在此期间返回空集合，批量动作不会作用到已经不在结果集里的记录上。这与 Filament 的 `deselectAllRecordsWhenFiltered` 默认开启一致，关闭开关是 `TableState::keep_selection_on_reload`。用户下一次勾选带回完整数组即自愈，`read_query_string` 也会复位该标志。
- modal 表单字段写在 `$modal:<action key>` 命名空间下。作用域是单个路径段（key 经转义），数字 key 因此不会被 store 当成数组下标而扩容；两个 modal 用同名字段不会共用一份状态，页面级同名字段也不受影响。handler 用 `modal_field(key, field)` 拼 store 路径，`Action::resolved_key(ctx)` 交出 key，`Action::modal_form()` 交出 modal 表单的 schema，交给 `Validator::from_schema` 与 `Dehydrator::from_schema` 派生这次提交的校验与提交面。

`examples/livecell-foundation` 的 `/a` 是可运行证据：一组带规则的字段、保存时的批量校验、提交面上的 `trim` 与小写归一，以及一个被排除在提交面之外的 disabled 字段。

## 编辑器字段

`RichText`、`CodeEditor` 与 `MarkdownEditor` 是三个编辑器字段。三者的字段值都是纯字符串，走与其他字段完全相同的 field store、校验与提交面，没有第二套状态通道。

浏览器库按字段挂载。`plugins/livecell/sdui/assets/vendor/` 内 vendor 了 Trix 2.1.19 的 UMD 产物、Prism 1.30.0 的 core 与七份语言 component，来源与 SHA-256 记在同目录的 `README.md`。它们由字段自己的 `script!(file:)` 随 `Html` 上浮。页面没有用到对应字段就一个字节都不下载，它们也不进 `runtime.js` bundle。Prism 的 core 必挂且排在 language component 之前。

仓库不 vendor Trix 官方的 `trix.css`。它有 469 行，超过 code-shape 的 350 行上限，而 Trix 的编辑能力不依赖它。工具栏与正文排版在 `plugins/livecell/sdui/assets/richtext.css` 里用 `--kxed-*` 变量重写。

```rust
use kxed_livecell_sdui::{CodeEditor, CodeSyntax, MarkdownEditor, RichText, RichTextTool};

# fn editors() {
RichText::make("body").label("Body").toolbar(&[RichTextTool::Bold, RichTextTool::Italic, RichTextTool::Link]);
CodeEditor::make("config").syntax(CodeSyntax::Toml).with_line_numbers().rows(20u16);
MarkdownEditor::make("readme").label("Readme").rows(16u16);
# }
```

`RichText` 渲染成 `.kxed-rich-text-editor` 容器，里面依次是承载值的 hidden input、`<trix-toolbar>` 与 `<trix-editor>`。wire 属性只挂在 hidden input 上，因为 browser runtime 的取值、防抖与 restore 只认 input、select、textarea 三种元素。回传由字段外壳上的 runtime 组件 `kxedRichtext` 完成：`x-on:trix-change="sync()"` 向 hidden input 派发一个冒泡的 `input` 事件。runtime 委托原生事件，`trix-change` 这样的自定义事件需要先转换成原生 `input`。morph 不 patch `<trix-editor>` 的子节点，改过的 hidden input 也保留浏览器侧的值（见 [LIVECELL.md 第 6 节](LIVECELL.md#6-render-和-morph)），同页其他 live 字段的往返不会清掉正在编辑的正文。`RichTextTool` 覆盖十三个工具，默认值等于 Trix 默认工具栏去掉附件按钮。

`CodeEditor` 把 `<pre class="kxed-code-editor-highlight"><code>` 与 `<textarea>` 叠在同一个网格区域，可选的行号列占第一列。`CodeSyntax` 覆盖 core 自带的 markup、css、clike、javascript，以及各带一份 component 的 rust、json、bash、sql、python、yaml、toml。默认值 `PlainText` 输出 `language-none`。语法是构造期取值而不是 `Closure`，因为 component 脚本必须在渲染前登记进字段资产。Tab 插入一级缩进且不跳焦点，Shift+Tab 退一级。行首没有缩进可退时不拦截默认行为，键盘焦点不会被困住。上色、行号、滚动跟随、缩进，以及 morph 后与 DOMContentLoaded 时的重新上色，都由 runtime 的 `kxedCodeEditor` 组件完成。

`MarkdownEditor` 的预览在服务端渲染，浏览器不加载任何 Markdown 库。`.kxed-markdown-wrap` 依次放工具栏、`<textarea>` 与预览区，字段默认带 400 毫秒 debounce 的 `LiveBinding::input()`，预览随既有 livecell 往返重渲染。转换基于 pulldown-cmark，开启 tables、strikethrough、task lists 与 footnotes 四个扩展。脚注的 `id` 与 `href` 改写为 `kxed-fn-` 加标签经 Unicode case folding 折叠后 UTF-8 字节的十六进制（`[^a]` 渲染为 `id="kxed-fn-61"`），用户标签不原样进入 `id`，不会占用页面上已有的 id。折叠与 pulldown-cmark 匹配脚注标签用同一套 unicase，它认作同一脚注的引用与定义（含 `[^SS]` 与 `[^ß]` 这类非 ASCII 大小写）得到同一个 id。`markdown_to_html` 与 `markdown_body` 也可以脱离字段单独用于只读展示。

三条安全边界：

1. Trix 产出的是浏览器来的 HTML，属于不可信输入。编辑时字段只把值写进 hidden input 的 `value` 属性并按属性规则转义，`<trix-editor>` 永远渲染成空元素。提交面由 `RichText` 默认打开的 `Dehydrate::sanitize_html` 先经 `sanitize_html` 清洗，handler 与 `dehydrate_state_using` 拿到的都是清洗后的文本。展示出口是 `TextEntry::html()` 与可搜索 `Select` 的 `option_html()`，二者输出前按同一白名单再清洗一次，因此改动白名单之前存入的数据也受约束。白名单基于 ammonia：标签只有 `div`、`br`、`strong`、`em`、`del`、`a`、`h1`、`blockquote`、`pre`、`ul`、`ol`、`li`（Trix 默认工具栏实际产出的元素）；`a` 只保留 `href`，scheme 限 `http`、`https`、`mailto`，相对地址整条去掉，并补 `rel="noopener noreferrer nofollow"`；`class`、`style`、`id` 与全部 `data-*`（含 `data-trix-*`）都不保留；`script` 与 `style` 连内容删除，注释删除，其余标签剥掉外壳保留文本。附件产出的 `figure` 与 `img` 不在白名单内，清洗后丢失。
2. Markdown 不透传原始 HTML。过滤器是有状态的：`Tag::HtmlBlock` 开始到结束之间的全部事件整段丢弃，块外的 `Event::Html` 与 `Event::InlineHtml` 逐个丢弃，跨空行的 `<script>`、注释与拆成多个事件的行内标签都不会到达页面，标签之间的文字按普通文本保留。链接与图片只放行 `http`、`https`、`mailto` 与无 scheme 的相对路径，`javascript:` 与 `data:` 连同承载它们的标签一起丢掉；开始标签的判定按嵌套顺序入栈，结束标签取栈顶判定，链接里嵌图片时各自成对放行或丢弃；判定前先剥掉空白与控制字符，认不出的 scheme 按拒绝处理。
3. 代码高亮是客户端行为，首屏 `<code>` 是转义后的纯文本。浏览器只写 `textContent` 不写 `innerHTML`，代码里的 `<script>` 与 `<img onerror>` 始终是文本节点。morph 会把 token 元素换回纯文本，`kxedCodeEditor` 因此在 `kxed:morph.updated` 后重新上色，组件只写 `textContent`。重新上色派发的 `input` 事件不冒泡，否则它会与 document 上的 model 监听互相触发成环。

两条使用约束：`RichText` 保持非 live，正文随下一次动作批次提交，不随每次 `trix-change` 往返服务端；Trix 的附件上传不在合同内，产品侧不要暴露拖拽或粘贴图片入口。

## 选择器字段

`Transfer`、`Cascader`、`Mentions` 与 `Autocomplete` 的候选全部由服务端求值和过滤，浏览器只做键盘导航、浮层开合与把渲染时算好的新值写回。四者共用 `plugins/livecell/sdui/assets/pickers.css` 与 `.kxed-picker-root` 容器，外观只读 `--kxed-*` 主题变量；`size(Size)` 是全部字段共用的 builder，`data-kxed-size` 写在 `.kxed-field` 外壳上，不写在 `.kxed-picker-root` 上，`disabled` 与 `readonly` 下不渲染浮层也不挂浏览器插件属性。

`Select`（原生单选）、`TreeSelect` 与 `Cascader` 没写 `placeholder` 时，空值显示同一条缺省占位，文案键 `sdui-select-placeholder`（「未选择」/ "Not selected"）。原生 `Select` 的占位是值为空串的首个 `<option>`，浏览器因此不会替用户默认选中第一个选项；字段必填（`required` 或隐含必填的规则）时占位带 `disabled`，选中某项后不能再选回空值，当前值没有对应选项时占位同时带 `selected`，与 Ant Select 选中后只能换选、不能回到占位一致；多选与可搜索 `Select` 是平铺的选项列表，没有占位。

| 字段 | 字段值 | 辅助 store 键 | 服务端校验 |
| --- | --- | --- | --- |
| `Transfer` | 目标侧 id 数组 | `{name}:search`、`{name}:page` | 只接受数据源里存在的 id；远程源用 `contains_with` |
| `Cascader` | 单选是路径数组，多选是路径数组的数组 | `{name}:active`、`{name}:search` | 路径必须沿当前树存在且未禁用；懒加载树用 `validate_path_with` |
| `Mentions` | 纯文本 | `{name}:mention` | 无额外规则 |
| `Autocomplete` | 自由文本 | 无 | 无额外规则 |

```rust
use kxed_livecell_sdui::{Autocomplete, Cascader, CascaderOption, Mentions, ShowChecked, Transfer, TransferItem};
# use kxed_livecell_sdui::{AutocompleteOption, ClosureCtx, MentionOption};
# fn load_page(_: &ClosureCtx<'_>) -> Vec<TransferItem> { Vec::new() }
# fn member_exists(_: &str, _: &ClosureCtx<'_>) -> bool { false }
# fn loaded_tree(_: &ClosureCtx<'_>) -> Vec<CascaderOption> { Vec::new() }
# fn region_exists(_: &[String], _: &ClosureCtx<'_>) -> bool { false }
# fn search_people(_: &ClosureCtx<'_>) -> Vec<MentionOption> { Vec::new() }
# fn suggest_cities(_: &ClosureCtx<'_>) -> Vec<AutocompleteOption> { Vec::new() }

# fn pickers() {
Transfer::make("members").items_with(|ctx| load_page(ctx)).contains_with(|id, ctx| member_exists(id, ctx)).searchable().has_more(true);
Cascader::make("region").options_with(|ctx| loaded_tree(ctx)).validate_path_with(|path, ctx| region_exists(path, ctx)).multiple().show_checked_strategy(ShowChecked::Child);
Mentions::make("comment").prefixes(['@', '#']).options_with(|ctx| search_people(ctx));
Autocomplete::make("city").options_with(|ctx| suggest_cities(ctx)).min_chars(2usize);
# }
```

`Transfer` 两侧是带原生 checkbox 的列表，表头的全选框在部分选中时显示 indeterminate。静态 `items` 在服务端按 `{name}:search` 过滤、按 `page_size` 与 `{name}:page` 分页；大数据源用 `items_with` 自己按这两个键取一页，`has_more` 决定是否渲染“加载更多”。移动按钮经 `$field.select` 写回整个目标数组。`one_way` 下目标侧没有勾选框，每行只有移除按钮。禁用条目不能被勾选或移动。

`Cascader` 的展开写 `{name}:active`，这是普通 `field:` 更新，会到达组件 `event`，应用在那里取回下一级，`options_with` 在下一次渲染交回。`CascaderOption::lazy()` 标记尚未加载子级的节点，展开时显示加载状态。单选默认只有末级可选，`change_on_select` 允许选中任意一级。多选时用 `show_checked_strategy(ShowChecked)` 决定值里放哪些路径，缺省 `Parent`，勾选联动与折叠规则和 `TreeSelect` 相同：同一棵树、同一组勾选，两个组件给出同样的展示值与提交值。禁用节点不参与联动，父节点全选只看可用子节点。多选的已选项排在触发器之外，显示折叠后的路径，移除键与聚焦触发器按 Backspace 的行为和 TreeSelect 相同；树里找不到的路径（懒加载尚未取回的层级）原样保留在值的末尾。搜索按完整路径标签匹配，`display_last_level` 让触发器只显示末级标签。

`Mentions` 在输入前缀字符（默认 `@`）后把前缀和查询词写入 `{name}:mention`，服务端据此求值候选；选中后浏览器在光标处替换查询词并清空查询。`MentionQuery::read` 供 `options_with` 解析当前前缀与查询词。

`Autocomplete` 与 `TextInput::datalist` 的区别是候选由服务端渲染成自定义 listbox，支持键盘导航、加载与空状态。静态候选按标签大小写不敏感过滤，`options_with` 的结果原样使用。

`ColorPicker::make(name)` 是原生 `<input type="color">`，字段值是浏览器给出的 `#rrggbb` 文本，`value(..)` 给初始值，标签、说明、校验与可见性等字段 builder 与其他字段相同；它不走上面四个选择器的浮层与服务端候选。

无障碍：输入控件与触发器是 `role="combobox"`，带 `aria-controls`、`aria-haspopup="listbox"` 与 `aria-expanded`；候选列表是 `role="listbox"`，选项是 `role="option"` 并带 `aria-selected`，Cascader 多选另带 `aria-checked`（含 `mixed`）。`plugins/livecell/engine/browser/extensions/combobox.ts` 处理方向键、Home、End、Enter、Escape 与 `aria-activedescendant`，morph 后恢复当前项。加载与空状态用 `role="status"` 播报。

### PinInput 与 MaskInput

两者都由可见输入框加一个隐藏的值载体组成。可见输入框只负责编辑，不带 `name` 与 wire 属性；字段的 `name`、`data-livecell-model`、`data-livecell-bind` 与 `data-livecell-restore` 挂在载体上，载体是带 `hidden` 与 `data-kxed-carrier` 的 text input。browser runtime 的 `pinMaskPlugin` 改写载体后派发 `input`，值填满时再派发 `change`，字段更新与表单提交都从载体读值。载体不用 `type="hidden"`：表单态恢复按 `value` 与 `defaultValue` 判脏，`type="hidden"` 判不出用户改动。`.on(...)` 绑定的动作留在可见输入框上；live 绑定只在 input 与 change 上生效。`$set(name, value)` 只写载体，可见格在下一次服务端渲染时更新。

`PinInput::make(name)` 渲染 `length(n)` 个单字符格，默认 4 格，放在 `role="group"` 容器里。label 的 `for` 指向首格，每格的 `aria-label` 缺省取目录里的 `sdui-pin-cell`，渲染时按格传入 Fluent 参数 `$index`（从 1 起的格序号）与 `$length`（格数），应用目录覆盖这一条即可换成别的语言或措辞；`cell_label(|index, length| ..)` 用闭包按同样两个参数逐格生成。`numeric()`（默认）与 `alphanumeric()` 决定每格的 `inputmode`、`pattern` 和服务端字符集。`mask()` 把每格渲染成 password 并按敏感字段处理。首格默认带 `autocomplete="one-time-code"`，`without_one_time_code()` 去掉。插件负责键入后跳格、空格退格回到前一格、粘贴过滤后分发，以及自动填充整码的分发。服务端注册 `pin_length` 与 `pin_charset` 两条规则：值必须是字符串或数字，字符数等于 `length`，每个字符属于所选字符集；缺席、Null 与空串交给 `required`，纯空白、数组与对象判为不合法。

`MaskInput::make(name, mask)` 的 `mask` 语法：`9` 是数字，`a` 是 ASCII 字母，`*` 是任意非控制字符，`\` 让下一个字符成为字面量，其余字符原样作为字面量。插件在输入时按 mask 实时格式化并保持光标位置；字面量只在其后有槽位被填时显示。placeholder 默认是把槽位写成 `_` 的 mask，`maxlength` 等于完整格式的长度，全数字槽位时加 `inputmode="numeric"`。服务端注册 `mask` 规则：值必须完整匹配格式化形态，或恰好是填满全部槽位的原值。提交面按 mask 规范化：默认提交格式化值，`unmasked()` 时只提交槽位字符，例如 `(555) 123-4567` 提交为 `5551234567`。规范化占用 `dehydrate_state_using`，两者不能同时声明。

### Rating、SegmentedControl 与 Chip

`Rating`、`SegmentedControl`、`Chip` 与 `ChipGroup` 都是原生 radio 或 checkbox 组加 CSS 的选择类字段，没有浏览器插件，键盘操作、勾选语义与表单提交交给原生控件；`live`、`required`、`disabled_if`、`readonly_if`、错误态与 label/hint 走同一套 `Field` chrome。

```rust
use kxed_livecell_sdui::{Chip, ChipGroup, ChipOption, Rating, SegmentedControl, SegmentedOption};

# fn choices() {
Rating::make("score").count(5u16).allow_half().allow_clear();
SegmentedControl::make("plan").options([SegmentedOption::new("basic", "Basic"), SegmentedOption::new("pro", "Pro")]).full_width();
Chip::make("agree").label("Accept terms");
ChipGroup::make("colors").options([ChipOption::new("red", "Red"), ChipOption::new("blue", "Blue")]).multiple();
# }
```

`Rating` 渲染 `role="radiogroup"`，每颗星是一个视觉隐藏的 radio 加一个倒序排布的 `<label>`，选中时 CSS 用通用兄弟选择器点亮它和视觉上更低的星。`count(u16)` 控制星数，默认 5；`allow_half()` 把精度改为 0.5。原生 radio 不能再点取消，`allow_clear()` 因此额外渲染取值为 `"0"` 的清零项。`readonly()` 不渲染表单控件，改为 `role="img"`、`aria-label="{值} / {满分}"` 的静态展示。`color(Color)` 覆盖选中色，默认 warning 色。字段的 `size(Size)` 换星号字号，sm 16、md 20、lg 24px。字段值是文本形式的分数（如 `"3.5"`）。

`SegmentedControl` 是单选分段控件，结构与 `ToggleButtons` 同源，选中态靠 `input:checked + span` 点亮。`SegmentedOption::icon(Html)` 在文案前插入 `aria-hidden` 图标，`disabled()` 与 `disabled_if(...)` 只禁用该选项。`full_width()` 让各项均分整行，`size(Size)` 输出 `data-kxed-size`。

`Chip` 是单个布尔字段，结构与 `Checkbox` 相同，药丸画在字段 label 上，说明与错误在药丸外另起一行：`plugins/livecell/sdui/assets/chip.css` 用 `:has(> input:checked)` 切换选中配色并加对勾。`ChipGroup` 是同一外观的选项组，默认单选走 radio，`multiple()` 切换为 checkbox；`disabled()` 只作用于单个 `ChipOption`。

### 日期字段

`DatePicker`、`DateTimePicker` 与 `TimePicker` 默认渲染浏览器原生控件。`calendar()` 改用服务端面板，面板不加载任何 JS 日历库。`RangePicker` 是日期区间字段。四者的字段值都是字符串，走同一套 field store、校验与提交面。

```rust
use kxed_livecell_sdui::{CalendarLevel, DatePicker, DateRange, RangePicker};

# fn dates(value: String) {
DatePicker::make("born").calendar().min("2020-01-01").close_on_date_selection();
DatePicker::make("period").level(CalendarLevel::Month).max("2026-12");
DatePicker::make("founded").level(CalendarLevel::Year);
RangePicker::make("stay").label("Stay").min("2026-01-01").clearable();
let stay = DateRange::parse(&value).filter(DateRange::is_complete);
# let _ = stay;
# }
```

服务端面板有日、月、年三级，对应 Mantine 的 month、year、decade 三级面板：

- 日面板按周排一个月。日期字段选日发 `$field.select`，日期时间字段发只换日期的 `$field.date`，翻月是 `$field.prev` / `$field.next`。
- 日面板标题是按钮，点击进入月面板；月面板标题进入年面板。年面板按 Ant Design 的十年页排 12 格，首尾两格属于相邻十年，带 `data-kxed-outside`。
- 面板状态只写 `{name}:month` 一条路径：月序号或 `YYYY-MM` 是日面板，`month:YYYY` 是月面板，`year:YYYY` 是年面板。切换面板与月、年面板翻页都是写整值的 `$field.select`，同一次渲染上重复点击落在同一位置。
- 格子在比字段粒度更细的层级上选值，在更粗的层级上下钻：日粒度字段点月格回到该月的日面板，点年格进入该年的月面板。

`level(CalendarLevel)` 决定取值粒度，即 MonthPicker 与 YearPicker 语义。`Month` 的字段值是 `YYYY-MM`，`Year` 是 `YYYY`。非日粒度没有通用的原生控件，因此总是渲染服务端面板，首屏就是该粒度的面板，store 里更细的面板状态会收成该粒度。文本输入框的 `pattern` 与 placeholder 跟随粒度。`min`、`max` 可写任意粒度：`2026-03` 作下界是 3 月 1 日，作上界是 3 月 31 日。整月或整年越界的格渲染成 disabled，不带 wire 属性。面板文案都可替换：`month_view_label`、`year_view_label`、`previous_year_label`、`next_year_label`、`previous_decade_label`、`next_decade_label`，与已有的 `month_labels`、`previous_month_label` 等并列。

`RangePicker` 对应 Ant Design RangePicker 与 Mantine `DatePickerInput type="range"`。字段值是 ISO 8601 区间写法 `YYYY-MM-DD/YYYY-MM-DD`，只填一端时是 `2026-01-05/`，未填写是空串，因此 `required` 与其他单值字段同样判定。`DateRange::parse` 把字段值解析成可选的两端，形状非法时返回 `None`。

渲染结构与 `PinInput` 相同：两个 `type="date"` 控件只是编辑面，`name`、live 绑定与 restore 标记挂在 `data-kxed-carrier` 载体上。外层 label 指向开始控件，两端的可访问名来自 `start_label` 与 `end_label`。browser runtime 的 `dateRangePlugin`（`plugins/livecell/engine/browser/extensions/date-range.ts`）在任一端 input 或 change 时把两端拼成整值写进载体并派发同名事件，同时把结束控件的 `min` 收紧到开始日期、开始控件的 `max` 收紧到结束日期。服务端渲染时做同样的收紧。

服务端规则共三条：`date_range` 判定形状合法、两端同时填写且开始不晚于结束；声明 `min` 与 `max` 时另有 `date_range_min` 与 `date_range_max`。空值只交给 `required`。`disabled()` 禁用整个字段，`disabled_start_if` 与 `disabled_end_if` 只禁用一端。`clearable()` 在有值且可编辑时渲染清空按钮，点击以 `$field.select` 把字段写成空串。

### TagsInput 与 PillsInput

Mantine 的 PillsInput 与 TagsInput 在 SDUI 里都由 `TagsInput` 承担，不另设组件。字段值是字符串数组，输入框文本按 `separator` 切分，每个 tag 渲染成带移除键的 `kxed-tag` 标签，移除键与 Cascader、TreeSelect 的同为 `kxed-tag-close`；输入框里退格删掉末尾的文字即删掉末项。

| 能力 | 声明 |
| --- | --- |
| 按键把输入断成标签 | `split_keys(["Enter"])` |
| 移除单个标签 | 默认，`$field.remove` 带下标与 tag 本身 |
| 数量上限 | `max_tags(n)`，分隔键到上限失效，服务端规则 `max_tags` |
| 去重 | `unique()`，浏览器取值去重，分隔键丢弃重复草稿，服务端规则 `distinct_tags` |
| 清空 | `clearable()`，有值且可编辑时以 `$field.select` 写成空数组 |
| 候选 | `suggestions([...])`，走原生 datalist |

`unique()` 在输入框上加 `data-livecell-unique`，runtime 的 `fieldValue` 据此只保留每个 tag 第一次出现。服务端规则按去掉首尾空白后的文本判重，拦住绕过浏览器写进来的重复值。

## 面板与导航

SDUI 提供面板的三段式布局、导航树与仪表盘组件，Fly 在其上提供 Panel 注册、权限、Resource 与账户流程。两层都使用既有的 LiveComponent 生命周期。

### 页面文案与 Document

`LiveComponent` 的 `title()`、`heading()` 与 `subheading()` 默认返回 `None`，`PageChrome::capture` 在 mount 之后抓一次，`title_or(fallback)` 在组件没有声明标题时回落到请求路径。本机首屏与 N>1 转发渲染走同一条取值，同一页在两条路径上标题一致。

`Document` 除了必需的 `main`，它接受 `sidebar`、`topbar` 与 `breadcrumb` 三个可选具名 slot。`set_body_attribute` 往 `<body>` 写属性，属性名经同一套校验挡住能撑破标签的取值。重名 slot 直接报 `DocumentError::DuplicateSlot`：两个 `main` 会渲染出两份 `data-livecell-page`，browser runtime 只会挂到其中一个上。

深色模式的首屏属性由同源 `plugins/livecell/engine/assets/theme.js` 写入：它是 Layout 默认资产，在 `<head>` 中排在 Morph 之前同步加载、不带 `defer`，早于首次绘制，因此不闪白；`Document::to_html` 不注入任何内联脚本。属性名是 `THEME_ATTRIBUTE`（`data-kxed-theme`），存储键是 `THEME_STORAGE_KEY`（`kxed-theme`）。写入的是偏好值本身，取值为 `system`、`light` 或 `dark`，不是解析后的配色。runtime 加载后用同样的规则重写同一个属性。`ThemeSwitch` 与 Mantine 的配色切换一致，默认三档依次是 Light、Dark、Auto，Auto 写入 `system`；它与 SegmentedControl 字段同一结构：`role="radiogroup"` 外壳不写 `data-kxed-size`，取 md 档，与同一行的折叠键、全局搜索、用户菜单和租户切换同高，每档是包着 `kxed-sr-only` radio 的 label，label 带 `data-kxed-theme-option`。服务端首帧按 Auto 选中，Alpine 接管后换成本地偏好：外壳写 `x-data="{mode: $theme.mode}"`，radio 写 `x-on:change="mode = $theme.set('dark')"` 与 `x-bind:checked="mode === 'dark'"`，不带 `data-livecell-model`，不进 field store。

`ThemeSwitch` 每档里是 `aria-hidden` 的图标（太阳、月亮与显示器，`kxed-segmented-icon`）加文字（`kxed-theme-switch-text`）：48rem 以上只显示文字，48rem 以下只显示图标，文字只对读屏可见，仍是该档的可访问名。全局搜索框不套字段外壳，边框、圆角、底色与 `--kxed-input-height` 高度画在输入框自身上，聚焦换主色边框。

`Viewer` 携带可信 subject、tenant 和可选登录 session 绑定。面板需要的显示名、头像、角色与租户列表是 `ViewerProfile`，组件在 mount 里读 `MountCtx::viewer_profile()`，在 render 里读 `RenderCtx::viewer_profile()`，两处是同一份。资料由外层宿主组件在 mount 里异步取得：它先 `MountCtx::set_viewer_profile` 再 mount 内层组件，render 时用 `RenderCtx::with_viewer_profile` 交下去；Fly 下来源是 `PanelAccess::profile`，见 [FLY.md 的 Panel](FLY.md#panel)。没有宿主提供时是全空的 `ViewerProfile`，页面照常渲染。`UserMenu::from_profile` 与 `TenantSwitcher::from_profile` 直接消费显示信息，不建立权限；`UserMenu::from_profile` 把角色写成菜单头的副标题（`subtitle`）。

`TenantSwitcher` 的条目有两种去向：导航式（缺省，`path_template` 或 `url_using`，`external()` 时整页跳转）只改地址，只适用于路径段即租户、进入页面不变更可信身份的产品；提交式（`submit_to(TenantSubmit::new(action, csrf))`）把每个条目渲染成带 CSRF 与租户标识隐藏字段的 POST 表单，由宿主端点校验成员关系、变更身份并轮换 session；`csrf` 必须是渲染页面的同一个请求里取得的 session 令牌（`kxed_plugin_session::csrf_token(&session)`），session 轮换后旧页面上的表单提交得到 403，所以它只适用于宿主自己渲染的普通 HTTP 页面。`more(Link)` 在条目之后加一项链接，只列出部分租户时指向完整列表。Fly Panel 的缺省账户菜单用导航式条目链到账户页的切换确认页，见 [FLY.md 的 Panel](FLY.md#panel)。

`UserMenu` 的 `link` 与 `action` 条目统一渲染成菜单行，悬停与键盘焦点取 `--kxed-default-hover`，键盘焦点环向内偏移。`UserMenu` 与 `TenantSwitcher` 声明 `role="menu"`，开合与键盘行为同下文的 [Menu](#menu)：都用 `kxedMenu` 与 `data-livecell-menu`，Enter 或方向键打开后焦点进入首项，上下方向键在条目间循环，Escape 收起并把焦点还给触发器，Tab 离开时收起；条目带 `tabindex="-1"`，触发器以 `aria-controls` 指向面板。`role="menu"` 的子树与 Menu 一致，只有 menuitem、分组与分隔线：`UserMenu` 的菜单头与条目容器是 `role="none"`，分隔线是 `role="separator"`；`TenantSwitcher` 的标题是 `role="group"` 分组的名字，空态是 `role="none"`，提交式条目的表单是 `role="none"`、按钮是 menuitem，标识不合法的租户是带 `aria-disabled="true"` 的 menuitem，读屏照样读出它，方向键漫游跳过它。面板 id 取 `key`，缺省取触发器文字，同一页上有两个同名下拉时要各给 `key`。

`UserMenu` 与 `TenantSwitcher` 的面板在 40rem 以下改为按视口左右各留 `--kxed-space-4` 展开，仍落在触发器下方，靠右的触发器不会把面板推出视口；`UserMenu` 的触发器在 40rem 以下只显示头像，名字只对读屏可见，仍是按钮的可访问名。触发器上的头像取 `Avatar` 的 sm 档几何（26px，`kxed-avatar` 加主题槽位 `kxed-user-menu-avatar`），整块 `aria-hidden`，图片叠在首字母上，地址不安全或加载失败时露出首字母，与顶栏里 sm 档的 `Avatar` 同大。

### 布局与导航

`PanelLayout` 渲染 sidebar、topbar 与 content 三段。内容最大宽度是 `ContentWidth` newtype，内置 `Narrow`、`Normal`、`Wide`、`Full` 四档，`custom(name, max)` 可以再加。它输出一个 `--kxed-content-max` 变量加一个 `data-kxed-content` 档位属性，不引入 utility 刻度。

sidebar 折叠态写在 `data-kxed-sidebar` 上。服务端先写默认值，runtime 的 `kxedSidebar` 组件接管后改同一个属性并写 `data-kxed-sidebar-ready`，首帧因此不闪；sdui 不再自带面板状态脚本。折叠偏好存 localStorage，键是 `PanelLayout::SIDEBAR_STORAGE_KEY`，不回传服务端。尺寸落在 8px 网格上：侧栏展开 256px、折叠 64px，顶栏 56px（border-box 读 `--kxed-topbar-height`，外框含上下 8px 内边距与 1px 底线），侧栏分组标题按 border-box 读 `--kxed-row-height-dense`，可折叠的 button 与不可折叠的 div 同高，内容边距与区块间距 24px（窄屏 16px）。桌面折叠只留图标列，条目文字改为仅读屏可见，链接的可访问名不丢；宽度切换与窄屏侧栏滑入都使用 `--kxed-duration-mid` 过渡，减少动效偏好下为零。`topbar_start`、`topbar_end`、`sidebar_header`、`sidebar_footer` 与 `header_action` 五个插槽收 `Closure<Html>`；顶栏右侧不收缩；48rem 以下顶栏换行，右侧控件放不进同一行时换到下一行靠右，面包屑不与它们重叠；右侧控件一行也放不下时在组内折行靠右，页面不出现横向滚动；同一断点下 `ThemeSwitch` 收成图标。

顶栏里的面包屑在任何宽度下都不折行：上级保持原宽，当前页放不下时省略，长面包屑下顶栏仍是 56px。`livecell.css` 把 `body` 的外边距归零，面板骨架贴满视口，顶栏与侧栏从视口左上角 (0, 0) 起排。

可折叠侧栏在窄屏默认关闭。打开时提供遮罩、关闭按钮、Escape 与 Tab 焦点约束，内容区暂时 inert；关闭后焦点返回触发按钮。桌面折叠偏好独立保留，浏览器存储不可用时仍能操作。`fixed_sidebar` 和 `without_sidebar` 不启用这套折叠交互。

桌面折叠后，没有图标的条目与分组头显示首字徽记（`kxed-nav-initial`，只在折叠态出现）。徽记在整棵可见树里比较没有图标的标签，比较不分大小写：首字不与别的标签重复时取首字（拉丁字母大写）；重复时补字，先取与公共前缀最长的同首字标签分开的那个字，标签本身是别人的前缀时按原文顺序取下一个字，空白不取，补完仍重复的继续补，最多三个字，例如「订单」「订单统计」「订单统计表」写成「订单」「订统」「订表」，「orders」与「Overview」写成「Or」与「Ov」；三个字仍分不出（例如只差大小写的「Orders」与「orders」）时改成首字加序号「O1」「O2」；同名标签共用一个徽记。条目多、首字容易重复的后台给每个条目配图标。每个条目与分组头外层是 placement 为 end 的 SDUI `Tooltip`，悬停或键盘聚焦时给出名称，条目带同步徽章时名称后附计数（`sdui-navigation-badge`，en 是「Orders (12)」、zh-CN 是「订单（12）」），展开态与窄屏不显示这层说明，被藏起的说明也不拦 Escape。侧栏自身滚动，栏内说明在支持 anchor positioning 的浏览器里锚定触发器 fixed 定位，越过侧栏右缘完整显示；不支持时留在侧栏内可能被裁切，名称仍可由读屏读出。

导航必须在 mount 里预先算好可见树。授权裁决是异步的，`render` 是同步的，两者不能在同一个调用里完成：

<!-- 不编译：`LiveComponent` 的 `mount` 方法体，引用所在组件的 `self.navigation`、`self.access` 与应用的 `navigation()` -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.navigation = navigation().resolve(&self.access, ctx.viewer(), ctx.path()).await?;
    Ok(())
}
```

`Navigation` 只是声明：分组、条目、图标、徽标、排序、激活判定与可见性。`Navigation::resolve` 返回 `Result<ResolvedNavigation, String>`：按 parent 重新嵌套、按 sort 稳定排序，把整棵树里全部需要裁决的目标（`public()` 条目与空 url 容器除外）按先序交给一次 `NavigationAccess::allows_all`，再对放行条目求值异步可见性，最后标好激活分支并丢掉空分组。嵌套与声明先后无关，同级按声明顺序排列；parent 成环的条目留在顶层。父条目被拒时整棵子树消失，子项的裁决与父项同批发出，结果按祖先链合取。`render` 只读这棵已经算好的树。不裁权时用同步的 `resolve_public`，它不求值异步可见性。

裁决分三种结果：`Ok(true)` 放行，`Ok(false)` 明确拒绝并隐藏该条目及其子树，`Err` 表示裁决本身失败，整次 `resolve` 以这个错误结束，不返回半棵树，调用方据此让本次 mount 或 event 失败而不是把失败当成拒绝。`allows_all` 的结果条数必须与输入相同，否则同样以错误结束；默认实现逐条调用 `allows`，同时在途最多 `NAVIGATION_CONCURRENCY`（8）个，不保序执行，先完成的裁决立即让出名额，结果按 `urls` 的顺序返回；宿主可以覆盖它，只校验一次会话再批量裁决。`NavigationItem::authorize_with(|viewer| async move { .. })` 挂一条按 viewer 异步求值的授权裁剪，闭包收 viewer 的副本，返回产出 `Result<bool, String>` 的 future；只对已放行的条目调用，同样最多 8 个在途；`Ok(false)` 隐藏条目及其子树，`Err` 让 `resolve` 失败。它与同步的 `visible` 分工不同：后者在 render 时求值，只决定展示。

裁决入口是 `NavigationAccess`，实现方把 `allows` 写成 `async fn`，要批量裁决时再写 `async fn allows_all`；`resolve` 收任何实现了它的值的引用。`navigation_access(|url, viewer| async move { .. })` 是适配器，闭包收路径与 viewer 的副本，返回产出 `Result<bool, String>` 的 future，`AllowAllNavigation` 全放行。它与 engine 侧宿主注入的 `NavigationAuthorizer` 是两个接口：后者裁决 navigate 与 remount 的目标路径，前者裁决导航里显示哪些条目。宿主应当把两者接到同一个 authz 服务上，否则会出现「看得见但点不开」或者相反的情况。

`NavigationBadge::deferred()` 让首屏只渲染一个空壳，推送端用 `navigation_badge_target(key)` 定位、`navigation_badge_html(key, text, color)` 生成内容，经 `EventCtx::morph` 送达；同一次推送再 morph 一次 `navigation_badge_name_target(key)`，内容是 `navigation_badge_name_html(key, label, count, ctx)`，折叠侧栏的名称说明随之带上计数（`count` 为空串时只写名称）。

侧栏里父子条目可能同时按前缀激活，渲染时只有最深的可见激活条目带 `aria-current="page"` 与 `data-kxed-active`，它的祖先改带 `data-kxed-trail`：当前页是 primary light 底，所在分支只换文字色，每深一层缩进 24px。没有可用地址的条目渲染成文本块：带子项时是次要文字，没有子项时按禁用态显示 `--kxed-disabled-color` 与 `cursor: not-allowed`，`SubNavigation` 里没有地址的条目同样按禁用态显示。`Breadcrumb::from_navigation` 按激活分支生成层级，`link_at(index, url)` 换掉其中一段的目标（例如所属列表带回原查询），最后一段强制渲染成带 `aria-current="page"` 的纯文本而不是链接。面包屑超过五段时只留首段与末尾三段，中间折成省略号，被折叠的层级名写进读屏文字，悬停时由向下展开的 SDUI `Tooltip` 显示。`SubNavigation` 复用同一套激活判定，渲染在内容区顶部，外观与默认 `Tabs` 相同。

`NavigationBadge::tooltip(text)` 的说明是包在徽章外的 SDUI `Tooltip`，morph 只替换带 id 的徽章本身，说明保留。桌面折叠后徽章收成条目右上角的圆点（对照 Ant Menu 折叠时的 Badge dot），文字留给读屏，徽章自己的说明不显示，由带计数的条目名称说明代替；延迟徽章的数字在渲染之后才由 morph 补上，首屏的名称说明只有名称，包在 `lc-` 加 `navigation_badge_name_target(key)` 的 span 里，推送端按上一段补上计数后与同步徽章一致。


`GlobalSearch` 的搜索词由 `GlobalSearchState` 保存。事件值是字符串时原样收下，`null` 记为空串，其他类型按 JSON 文本收下；收下时与 `Table` 一样截到 `MAX_SEARCH_CHARS`（256 个字符），`set_term` 回填的词同样截断，截断后与当前词相同的输入不再取数。搜索词去掉首尾空白后的字符数达到最小长度（`min_length`，默认 `DEFAULT_MIN_LENGTH` 为 2）才会取数，不够长时清空结果、回到初始态，也不调用数据源。取数时把去掉首尾空白后的词放进 `SearchQuery`，连同 `limit` 与 viewer 一起交给 `GlobalSearchSource::search`（自己实现时写 `async fn search`，已有异步函数时用 `search_loader(闭包)`），数据源自行决定如何匹配；返回的结果超过 `limit`（默认 `DEFAULT_SEARCH_LIMIT`）时按顺序截到 `limit` 条。`limit` 只限制结果条数。数据源失败时返回 `GlobalSearchError`，面板保留上一批结果并显示错误文案。键盘行为由 runtime 的 `kxedSearch` 完成：上下键在面板里的结果之间移动高亮，回车点击高亮的结果链接；面板开着时 Escape 只收起面板，不触发 `type="search"` 清空输入的默认行为，面板已收起时 Escape 交给浏览器。

聚合多个数据域的数据源让一个域失败不拖垮其他域时，在结果里放 `SearchResult::failed(group, message)`：面板在该组里把 `message` 写成 `role="alert"` 的说明行，它没有链接，不计入键盘下标，上下键跳过它。Fly 的 Panel 全局搜索就这样报告单组失败。

`FusedGroup::make()` 把若干字段熔接成一个视觉整体：内侧圆角去掉，只保留整组外缘的圆角，聚焦的控件抬到同级之上让焦点环可见。子项经 `schema(..)` 或 `child(..)` 给出，效果全部由 CSS 完成，服务端只给外壳一个 class；`label(..)` 写成整组的 `aria-label`，让屏幕阅读器知道它们是一组，没有 label 时不写空属性。列跨度与可见性 builder 与其他布局组件相同。

`Dashboard` 是 header、body、footer 三段 widget 栅格，可配基础与三档断点的列数以及 widget 排序，复用 本文的 widget 与响应式栅格，不新造断点体系。widget 闭包的求值根用 `data(Value)` 或在 mount 与 event 里 `set_data` 给出；取数的结论是 `ViewState`，与 `StatusView` 同一个词，用 `state(ViewState)` 或 `set_state` 交代，`view_state()` 读回，缺省 `Ready`。其余状态按 `StatusView` 的呈现换掉三段栅格、保留页头：`Loading` 是活动骨架，`Empty` 是空态（缺省 `EmptyState`），`Error(message)` 是错误结果页，`Forbidden` 与 `NotFound` 是 403 与 404 结果页。`status_view(|view| ..)` 收到这个 `StatusView`，用它自己的 `empty`、`retry(action)`、`retry_label`、`loading`、`error`、`forbidden` 与 `not_found` 定制呈现，例如工作台空态介绍用途并给出开始工作的入口、读取失败放重试按钮、403 换成带申请权限入口的页面。指标因此不会在没取到数据时显示成一排 0。整页的 `ViewState` 管整块仪表盘，单块卡片的数据另用 widget 的 `state(ViewState)` 交代，规则见[只读详情与仪表盘](#只读详情与仪表盘)。

`ResourcePage` 提供标题和页头动作，`FormState` 管理表单回填与恢复，`render_form` 接收应用提供的提交按钮和取消链接。它们不调用业务 service。Resource、CRUD、关联及租户数据约束由 [Fly](FLY.md) 定义。

## 认证表单

这里的组件只负责呈现。用户名、密码和可选 TOTP 的业务流程由应用或 Fly 提供。`LoginForm` 给出 username、password 与 remember 三个字段，autocomplete 分别是 `username` 与 `current-password`。密码走 `TextInput::password()`，因此默认敏感：值不进 `data-livecell-store` 快照，重挂后为空。remember 字段由提交 handler 交给 `kxed_plugin_auth::LoginOptions::remember`，见 [认证配置](AUTH.md#配置)。

原生 HTTP 表单可以使用 `AccountPage`、`AccountForm` 和 `AccountInput`。页面按 builder 调用顺序组合内容与表单，生成标题、标签、错误或成功反馈，支持 `lang`、`class` 和应用自有 `style`。`document(csrf)` 把宿主提供的 token 写入每个 POST 表单；组件不生成或验证 token，也不建立 session。输入项与 schema 字段同向，缺省可选，必填项写 `.required()`，标签后出现必填标记并带 `required` 与 `aria-required`。密码输入分 `AccountInput::new_password(name, label)` 与 `current_password(name, label)`，分别带 `autocomplete="new-password"` 与 `"current-password"`，不回显值，不进入 Livecell 字段模型。`AccountInput::checkbox(name, label, checked)` 是勾选项，勾选时提交 `name=1`。`AccountInput::error` 把校验错误渲染在该输入下方，并以 `aria-invalid` 与 `aria-describedby` 关联。

Fly host 使用这些通用组件，并显式附加自己的后台主题。页面自带 runtime 的 `tokens.css`，因此不经 Livecell 渲染也能读到 `--kxed-*` 主题变量。版式按 Ant 表单页：标签在输入框上方，错误文案紧贴输入框下方；多个表单之间用分隔线隔开，每个表单末尾的提交按钮左对齐；页面只有一个表单时，主色提交按钮撑满宽度。非主色提交按钮渲染成 `Color::Default` 描边按钮。

TOTP 分三个表单。

`TotpChallengeForm` 是六位数字验证。控件带 `inputmode="numeric"` 与 `autocomplete="one-time-code"`，`Rule::regex("[0-9]{6}")` 同时产出 `pattern` 属性与服务端判定。

`TotpSetupForm` 展示密钥与 otpauth URI，两者只读可复制并排除在提交面之外。二维码是 `qr(Html)` 插槽，不引入二维码库。恢复码列表配一个 `Rule::accepted()` 的确认框。

`TotpDisableForm` 要求当前密码或验证码二选一。判定挂在密码字段上，错误因此只出现一次。

四个表单各自给出 `schema()`、`validator()` 与可选的 `submit(Action)`。`SimplePage` 是配套的窄页面壳，用于登录这类不在面板骨架里的页面。

这些组件只提供认证表单。RFC 6238 计算、密钥生成、时间窗口与漂移容忍由宿主认证 service 实现，不能因为渲染了 TOTP 表单就认为认证流程已经建立。

框架不提供邮件通道，因此不实现经邮件的自助密码重置、邮箱验证、更换邮箱或邮件 MFA。自助的账号找回流程由应用定义；Fly 应用里忘记密码的账户由运维用 `fly user password` 命令重置，丢失验证器的账户用 `fly totp reset` 清除两步验证，见 [Fly 账户运维命令](FLY.md#账户运维命令)。

## 表单和动作状态

`FormState::scoped(modal_scope(key))` 只捕获和提交对应 modal 的字段，校验错误保留完整命名域。普通表单不提交 `$table`、`$modal` 等框架状态。行内与批量动作的 modal 从页面 store 恢复输入，不从记录或页面的同名字段补值。`Table::row_action` 与 `bulk_action` 追加单个动作，复数形式 `row_actions` 与 `bulk_actions` 替换整组。browser 的 `message.completed` hook 带 `valid`，Modal 只在目标匹配且校验通过时关闭；应用可以向 `modal_scope(key)` 写入校验错误，显示整个动作的失败原因并保留弹窗。这条原因渲染成带 `role="alert"` 的 `.kxed-modal-error`。弹窗页脚右对齐，取消按钮是 `Color::Default` 描边按钮，提交按钮沿用动作自己的颜色。

## 反馈

反馈组件只呈现调用方在 `mount` 或 `event` 里得出的状态，不取数、不轮询。它们都是普通 `SchemaComponent`，样式由 `plugins/livecell/sdui/assets/feedback.css` 与 `plugins/livecell/sdui/assets/progress.css` 随 `Html` 上浮。摆放与交互按 Ant 反馈规范，外观取 Mantine 默认主题。

按操作阶段选组件：

- 操作前：`Tooltip` 只解释图标、图形或链接，不放操作；需要链接或按钮的说明用 `Popover`。组件库给用户看的悬停说明只有 `Tooltip` 一种：`Button`、`Link`、`Action`、`ActionGroup`、`Menu`、`Popover`、`Popconfirm`、`Drawer` 触发器、`UserMenu` 与 `TenantSwitcher` 的 `tooltip`，字段的 `tooltip`（label 后的问号标记；控件的 `aria-describedby` 指向说明面板），`ToggleButtons::tooltips`，表格列的 `tooltip` 与被 `limit`、`words` 截断单元格的完整原文，Infolist entry 的 `tooltip`，`AvatarGroup` 折叠徽标列出的名字，表头整页选择框、日历标题按钮的切换用途，侧栏折叠后的导航名称、导航徽章说明、富文本与 Markdown 工具栏按钮的全名、面包屑省略号里的层级名，都不写原生 `title`。
  - 带菜单或对话框状态的组件（下拉、Popover、Popconfirm、带 modal 的 Action、Drawer）把说明包在整个组件外，`aria-describedby` 写在触发按钮上，菜单或对话框打开时说明收起。
  - 原生 `title` 只留在两处无障碍必需、又挂不上 Tooltip 的地方：原生 `<select>` 的 `<option>`（选项说明，`<option>` 里不能放元素）与图表 SVG 的 `<title>` 子元素（图形的可访问名）。自定义 action 渲染完控件后调用 `ActionChrome::wrap_tooltip(ctx, html)`，自定义表格列的单元格内容由 `PreparedColumn::wrap_cell_tooltip(body)` 包上列的说明，`plugins/livecell/sdui/src/tests/tooltips.rs` 逐个组件断言没有原生 `title`，并断言多行表格、两张表与多个 Infolist entry 重复同一段说明时没有重复 id，新组件加说明 builder 时在那里登记。
  - `Popconfirm` 只用于删除、撤销发布这类不可逆操作，可撤回的操作直接执行，再在成功通知里给出撤销动作。
- 操作中：命令在途用 `Spin` 或 `LoadingOverlay` 的 `while_loading`，首屏或整块内容未到用 `Skeleton`；预计超过 2 秒的操作用 `Progress` 告知进度，长时间操作同时提供取消。
- 操作后：成功用 `Notification::success` 轻提示并自动消失；失败就地说明，字段错误走校验信息，整块失败用 `Alert`，后台任务失败用常驻的 `Notification::danger`。`ResultView` 只用于长流程最后一步或需要展示大量结论信息的场景，轻量反馈不跳结果页。

`ResultView` 对标 Ant Result，`ResultStatus` 取 `Success`、`Error`、`Info`、`Warning`、`Forbidden`（403）、`NotFound`（404）与 `ServerError`（500）。状态写进 `data-status`，颜色取对应语义色，404 取中性的 `Color::Default`。403、404、500 以状态码本身作图形，不画装饰插图。`Error` 与 `ServerError` 带 `role="alert"`，其余带 `role="status"`。版式自上而下是 72px 图形、24px 标题、14px 弱化说明、操作区与补充内容，补充内容放在浅底块里。标题缺省取 `ResultStatus::default_title`，自定义标题按「对象 + 动作 + 结果」组织，失败类写「无法完成」而不是笼统的失败；`extra` 放操作，按 Ant 建议不超过 2 个且主操作在前，`content` 放补充内容，例如失败明细。结果页插入时淡入，时长取 `--kxed-duration-slow`。

`EmptyState` 对标 Ant Empty 与 Mantine EmptyState，给出图形、标题、说明与动作，`simple()` 是用于狭小位置的紧凑形态。说明要写清为什么为空，无数据与首次使用的空态在 `actions` 里给出下一步，例如新建第一条记录或清除筛选；用户清空后的完成态只给说明。`Skeleton` 按最终版式占位：默认是标题加三行段落，`with_avatar`、`rows`（上限 12）、`round` 与 `active` 调整形态，`Skeleton::blocks` 组合头像、按钮、输入框与图片占位块。按钮与输入框占位的高度等于同档控件，跟随所在字段或工具条的 `data-kxed-size`，`size(Size)` 显式指定档位。占位块取 Mantine 的 gray-3（深色 dark-4）。骨架外层带 `role="status"`、`aria-busy="true"` 与读屏文案，占位块整体 `aria-hidden`。`active` 的透明度呼吸动画在系统开启减少动态效果时关闭。`loading(false)` 时直接渲染 `content`。

`Progress` 覆盖线形、环形（`Progress::circle`）与仪表盘（`Progress::dashboard`）。百分比先夹进 `0..=100`，非有限值按 0 处理，然后才写进 `--kxed-progress`、SVG 属性与 `aria-valuenow`，越界输入不会画出溢出的条。根元素是带 `aria-label`、`aria-valuemin`、`aria-valuemax`、`aria-valuenow` 与 `aria-valuetext` 的 `progressbar`。状态缺省时满 100 视为 `Success`，`status` 与 `color` 可以覆盖。`steps(n)` 把线形条分成 n 格（上限 50），`section(value, color, label)` 组成多段条，累计超过 100 的部分被截掉。线形条取 Mantine Progress 的取值：高度 5/8/12px、sm 圆角、gray-2（深色 dark-4）底轨、实色填充，进行中状态画流动斜纹。`RingProgress` 对标 Mantine RingProgress：多段环加环心内容，整张图以 `role="img"` 加「名称: 段名 百分比」的汇总文字暴露给读屏。

加载指示有两个可见性来源。`Spin::spinning(bool)` 与 `LoadingOverlay::visible(bool)` 由服务端求值，适合 `mount` 里已知的加载状态。`while_loading(targets)` 挂上 runtime 已实现的 `data-livecell-loading` 与 `data-livecell-target`，命令在途即显示、响应到达即隐藏，不需要往返。`Spin::content` 与 `LoadingOverlay::content` 自带定位容器，服务端判定加载中时容器带 `aria-busy="true"`。不带 `content` 的 `LoadingOverlay` 覆盖最近的定位祖先。指示器是 Mantine oval loader，`Size::Xs` 与 `Sm` 对应 22px，`Md`、`Lg` 对应 36、44px，旋转周期是 `--kxed-loop-spin`；`LoadingOverlay` 的遮罩是 75% 不透明的页面底色，出现时淡入。

`Alert` 是不打断操作、不自动消失的就地提示，优先放在所属区块顶部。它取 `Success`、`Info`、`Warning` 与 `Error` 四种类型，外观是 Mantine light variant：语义色浅底、标题与图标取语义色、正文保持正文色。警告与错误带 `role="alert"`，其余带 `role="status"`。`description`、`actions`、`banner` 与 `without_icon` 调整内容与形态；视口不超过 40rem 时带 `actions` 的提示把动作换到正文下方，标题与正文整词换行，只有超长的单个词才在词中折断。`closable` 的关闭是纯值的 Alpine 局部状态 `{shown:true}`，Alpine morph 保留作用域状态，关掉的提示不会被下一次服务端渲染重新弹出。需要服务端记住关闭时用 `close_action(name)`，关闭按钮同时发出这个动作。

`OfflineNotice` 是断线提示条：外层带 `data-livecell-offline`（`OFFLINE_ATTRIBUTE`）、`hidden` 与 `aria-hidden="true"`，runtime 在已建立的连接断开超过 1 s 后显示它、重连握手完成后收起，显隐规则见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)；内容是一条通栏 warning `Alert`，出现时打断播报。缺省文案是 `sdui-offline` 与 `sdui-offline-detail`，按 page locale 解析，`title` 与 `description` 可以替换。它固定在视口底部居中，不占文档流、不挡顶栏，显隐时淡入淡出；40rem 以下与通知栈一样距底边和左右各留 `--kxed-space-3`，标题与说明各占一行、超出省略，高度 `--kxed-offline-notice-block-size` 只由 token 算出；显示期间通知栈的底边让出这个高度再加 `--kxed-space-3`，两者上下排开，失败通知不会跳到顶部盖住顶栏，不依赖 CSS anchor 定位，各浏览器排法相同。样式在 `plugins/livecell/sdui/assets/offline-notice.css`，随 `Html` 上浮。不用 Fly 的 SDUI 页面在页面骨架里放一个即可接入，Fly 的 Panel 骨架已经放了：

<!-- 不编译：写在 `render` 方法体里，引用所在组件的 `layout` -->
```rust,ignore
use kxed_livecell_sdui::{OfflineNotice, Schema};

Schema::new().component(OfflineNotice::make()).component(layout)
```

`StatusView` 把一块内容区的加载、空态、读取失败、权限拒绝与资源不存在分开呈现。调用方在 `mount` 或 `event` 里得出 `ViewState`（`Ready`、`Loading`、`Empty`、`Error(message)`、`Forbidden`、`NotFound`），组件只做选择。默认呈现依次是活动骨架、`EmptyState`、带 `message` 的错误 `ResultView`、403 `ResultView` 与 404 `ResultView`，`loading`、`empty`、`error`、`forbidden`、`not_found` 可以各自替换。`retry(action)` 在默认读取失败呈现的操作区放一个重试按钮，点击发出该动作，`retry_label` 改按钮文字；替换了 `error` 后由替换组件自己给出出路。`NotFound` 表示要看的记录或页面不存在，与空列表和读取失败区分：它是 `role="status"` 的结论，不重试。`ViewState::result_status()` 给出结论类状态对应的 `ResultStatus`（`Error`、`Forbidden`、`NotFound`），就绪、加载与空态返回 `None`。`Error` 携带的文案原样显示给最终用户，不能带 SQL、连接串或堆栈。Fly 页面用它满足「加载、空态、错误与权限拒绝必须区分」的要求。

<!-- 不编译：写在 `render` 方法体里，引用所在组件的 `self.state`、`self.table` 与应用的 `orders_table` -->
```rust,ignore
use kxed_livecell_sdui::{Schema, StatusView, ViewState};

StatusView::make(self.state.clone()).content(Schema::new().component(orders_table(&self.table))).retry("reloadOrders")
```

`Notification` 在 event 里用 `send(ctx)` 投递一条富通知；在事件之外按收件人投递时把它整个交给会话通知，kxed 应用写 `ctx.livecell()?.notify(uid, &notification).await?`（`&Notification` 转成 `LiveNotice`），规则见 [LIVECELL 的事件之外通知用户](LIVECELL.md#事件之外通知用户)。`notification_renderer()` 是它的渲染器：开了 `sdui` 的 `LivecellPlugin` 构造时缺省装上，只用 runtime 时经 `LivecellRuntime::set_notification_renderer` 注册。它是 SDUI 的 builder，与 engine 存进 session mailbox 的记录类型 `kxed_livecell::NotificationRecord` 是两个类型、名字不同，glob 导入两个 crate 时不会互相遮蔽；渲染器回调收到的是 `&[NotificationRecord]`。

通知出现在视口右上角；40rem 以下顶栏占满整行，常驻的失败通知会盖住用户菜单，通知栈因此改到视口底部、左右各留 `--kxed-space-3`，`OfflineNotice` 显示期间移到断线条上方，位置变化以 `--kxed-duration-mid` 过渡（减少动态效果时为零）。外观是 Mantine Notification：白底、shadow-lg、左侧 6px（`--kxed-notification-bar-width`）语义色条，带图标时色条收起、图标放进语义色实心圆；标题 14px 中等字重，有标题时正文取弱化色；已读（`data-read="true"`）时标题与正文都取次要文字色 `--kxed-muted`、色条换成边框色，不用透明度，文字对比度仍不低于 4.5:1。关闭键写 `data-livecell-click="$notifications.close"` 加 `data-livecell-params='[{"id":"..."}]'`，自动消失由 `x-data="kxedNotification({ms: N})"` 计时。

level 只有 `info`、`success`、`warning`、`danger` 四个取值（`LEVEL_INFO` 等常量），`level(..)` 写其他字符串时没有对应的颜色，也不打断读屏。`success`、`info`、`warning` 默认 5 秒后自动消失，悬停或聚焦时暂停计时；`danger` 默认常驻，只能由用户关闭，失败提示不会在用户看到之前消失，需要自动消失时再调 `duration(Duration::from_secs(8))`，`Duration::ZERO` 与 `persistent()` 都是常驻。通知从右侧滑入，40rem 以下通知栈在底部时自下而上进入，时长取 `--kxed-duration-mid`。同时最多显示 `DEFAULT_NOTIFICATION_LIMIT`（5）条，`NotificationTheme::limit(n)` 调整；超出的通知按投递顺序排队，前面的关闭或到点消失后依次显示，自动消失的计时从显示时开始。关闭键的可访问名默认按通知所在 page 的 locale 取 `sdui-notification-close`，应用目录可替换，`NotificationTheme::close_label` 设定后所有 locale 都用它，见 [界面语言](#界面语言)。

N>1 下会话通知经 relay 扇出到其余节点，写法与 N=1 相同：图标与动作随 `message()` 一起转发，发送节点先剥掉本进程封印验不过的片段，接收节点对剩下的片段做结构检查（规则同 [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出)的 relay morph 检查）后重新封印，未通过的片段丢弃并写一条 warn。plugin 没有启用 `sdui` feature 时不做封印处理，只有标题与正文到达其余节点。

## 浮层

浮层内容全部由服务端预先渲染，开合与焦点由 runtime 注册的 Alpine CSP 组件管理：Popover、Popconfirm 与浮层筛选用 `kxedDisclosure`，Menu 用 `kxedMenu` 与 `kxedSubmenu`，Drawer 用 `kxedDrawer`，HoverCard 与 Tooltip 用 `kxedHover`。样式由 `plugins/livecell/sdui/assets/overlay.css` 随 `Html` 上浮，Menu 另用 `plugins/livecell/sdui/assets/menu.css`。

外观取 Mantine：Drawer 遮罩是 `--kxed-overlay`，面板是页面底色加 shadow-xl，宽度与 Modal 共用尺寸表里的阶梯；Popover、Popconfirm 与 HoverCard 是白底、默认边框、sm 圆角与 shadow-md；Tooltip 在浅色方案是 gray-9 底白字，深色方案是 gray-2 底黑字，同样带 shadow-md。开合都有动效，只动透明度、位移与缩放：进入与离开成对，进入取 out 曲线、离开取 in 曲线，离开同档或快一档，各浮层取哪一对 class 见[设计系统的动效表](#动效)。系统开启减少动态效果时时长 token 为 0，开合立即完成。

`Drawer` 从视口一侧滑出，`DrawerPlacement` 取 `Start`、`End`、`Top`、`Bottom`，其中 `Start` 与 `End` 跟随书写方向；`size(OverlaySize)` 取 `Sm`、`Md`、`Lg`、`Xl`、`Full`，与 `Modal::size` 共用同一宽度阶梯，写进 `data-kxed-overlay-size`，`Md` 不写。`heading`、`description`、`schema` 与 `footer` 组成面板，`trigger(label)` 或 `trigger_chrome(ActionChrome)` 在旁边渲染打开按钮。Drawer 字段是页面字段，不像 Modal 那样放进独立命名空间；Drawer 表单用 `close_after(action)` 在该动作成功完成后收起，校验失败时保持打开。

Drawer 的开合是服务端状态，写在 field store 的 `$drawer.<key>` 下（`DRAWER_FIELD_ROOT`、`drawer_field(key)`）。key 规整成只含字母、数字、`-` 与 `_` 的段，纯数字 key 补 `_` 前缀，否则 store 会把 `$drawer` 建成数组。面板里的隐藏 input 承载这个值，`$set` 与服务端 morph 都改它，`$get` 先读它，因此批次发出后到响应回来之前开合不会回弹。浏览器改动的开合随下一次批次或重挂回到服务端；`live()` 让每次开合立即以 `field:$drawer.<key>` 更新送到组件 `event`，`DrawerToggle::from_event` 解出 key 与开合，handler 可以在打开时取数。handler 用 `Drawer::open_in(context, key)` 与 `Drawer::close_in(context, key)` 在 event 中开合，写入随本次响应落进 store。store 没有记录时取 `open(...)` 的默认值。开合状态在 store 与快照里，重挂与跨节点重挂后原样恢复。

模态 Drawer 的面板带 `role="dialog"`、`aria-modal="true"`、`aria-labelledby`、可选 `aria-describedby`、`tabindex="-1"`、遮罩与 Tab 焦点陷阱；`non_modal()` 去掉遮罩、陷阱与 `aria-modal`。打开时焦点移进面板，关闭时还给打开前的焦点元素，该元素已被 morph 摘掉时还给触发按钮；开合跟踪以服务端开合初始化，页面载入与 morph 不会被当成一次打开而抢走焦点。Escape、遮罩与关闭按钮默认都能关闭面板，分别用 `without_close_on_escape`、`without_close_on_backdrop` 与 `without_close_button` 关掉，前两者另有收闭包的 `_if` 变体；Modal 的 `without_close_on_escape` 同名同义。嵌套浮层的按键会冒泡，Drawer 只处理起点最近对话框就是自己的 Tab 与 Escape，内层 Drawer、Modal 或 Popconfirm 的 Escape 不会连带关掉外层。

`Popconfirm::make(action)` 是贴着触发按钮弹出的轻量确认，对标 Ant Popconfirm，只用于不可逆操作。标题用问句写清对象与后果，取消按钮是中性的 `Color::Default` 描边按钮，确认按钮默认 `Color::Danger`。触发按钮不带任何 wire 属性，结构化 call（`arguments` 与 `metadata`）只挂在面板里的确认按钮上，因此点开浮层不会执行动作。面板是带 `aria-labelledby` 与可选 `aria-describedby` 的 `alertdialog`，打开时焦点落在取消按钮上，回车不会直接执行破坏性动作；Escape 与取消收起并把焦点还给触发按钮；点击外部同样收起，焦点落在 body 或已收起的面板里时还给触发按钮，点到其他可聚焦控件时焦点留在该控件上。面板只在匹配动作的校验通过的 `message.completed` 上收起，与 Modal 一致。默认 key 是动作名，同一动作在一页出现多次时用 `key` 区分。

`Popover` 点击触发按钮后展开非模态 `role="dialog"` 面板，`heading` 同时是面板的可访问名，缺省时以触发按钮文字命名。打开时焦点移到面板内第一个可聚焦元素，焦点离开锚点、点击外部或 Escape 都会收起。`HoverCard::make(key, target)` 在指针停留或键盘聚焦时展开预览卡片，悬停延迟缺省由 runtime 读 `--kxed-delay-hover-open` 与 `--kxed-delay-hover-close`（都是 0.1s），`open_delay` 与 `close_delay` 以 `Duration` 覆盖单个组件，Tooltip 同样；聚焦立即展开。`Tooltip::make(text, component)` 与 `Tooltip::html(text, html)` 在悬停或聚焦时显示 `role="tooltip"` 的说明，`aria-describedby` 在服务端写进目标的根元素，morph 不会冲掉它；目标根元素不是原生可聚焦元素时用 `focusable()` 补 `tabindex="0"`。

默认 id 由说明文字导出，同一文字导出同一个 id；同一段说明在一页里出现多次时用 `key` 按行键或序号区分，否则 id 重复。组件库内置的重复调用点自带区分：表格单元格的说明按表、行键与列名导出 id，表头整页选择框按表导出，Infolist entry 按 entry 名导出，`ActionChrome::tooltip` 按说明、控件 markup 与 ctx 名字导出（表格行动作的 ctx 名字是本表命名空间加行键）。`AvatarGroup` 折叠徽标、日历标题与富文本、Markdown 工具栏按钮的说明仍按文字导出，同一页放两个说明相同的这类组件时 id 相同。`ActionChrome::tooltip` 也渲染成这个组件，规则见[反馈](#反馈)。

`OverlayPlacement` 取 `Bottom`、`Top`、`Start`、`End`，写进 `data-placement`，定位全部由 CSS 完成，runtime 不做碰撞测量。支持 CSS anchor positioning（`anchor-scope` 与 `position-try-fallbacks`，Chrome 131、Safari 26、Firefox 147 起）的浏览器里，面板在任何视口宽度下都改为 `position: fixed` 并锚定所在的 `.kxed-overlay-anchor`，不再被祖先的 `overflow` 裁切；按给定方向放不下时先贴着触发器一端铺开，再翻到另一侧，四周与触发器和视口边各隔 `--kxed-space-2`，窄屏上的面板因此同样出现在触发按钮旁边。字段问号与表头整页选择框的 Tooltip 固定出在锚点的行尾一侧（`End`），它们常贴着页面起始边，居中出在上方会被视口裁掉一截。不支持 anchor positioning 的浏览器沿用绝对定位，不做视口避让；其中视口不超过 40rem 时 Popover、Popconfirm 与 HoverCard 的面板改为贴视口底部、左右各留 `--kxed-space-4` 展开，任何位置的触发按钮都不会让面板越出视口，Tooltip 不受影响。浮层常挂在表格行操作与按钮这类不折行的容器里，Modal、Drawer、锚点浮层面板与 Tooltip 的根都把 `white-space` 设回 `normal`，标题与说明在面板宽度内折行。

`Affix` 把内容钉在视口里：`StickyTop` 与 `StickyBottom` 是粘性吸附，`FixedEnd` 与 `FixedStart` 固定在视口下角，偏移量是写进 `--kxed-affix-offset` 的像素数，不监听滚动事件，容器 class 是 `kxed-affix-container`。Tooltip 与 HoverCard 默认开、关延时都是 100ms，用 `open_delay`、`close_delay` 覆盖。

```rust
use kxed_livecell_sdui::{Button, Drawer, DrawerPlacement, Popconfirm, Schema, TextInput};
use serde_json::json;

# fn order_overlays(id: u64) {
Drawer::make("edit-order")
    .heading("Edit order")
    .placement(DrawerPlacement::End)
    .trigger("Edit")
    .live()
    .schema(Schema::new().component(TextInput::make("note")))
    .footer(Schema::new().component(Button::make("Save").action("saveOrder")))
    .close_after("saveOrder");

Popconfirm::make("deleteOrder").label("Delete").key(format!("delete-{id}")).arguments([json!(id)]).title("Delete this order?");
# }
```

### Menu

`Menu::make(label)` 是下拉菜单，对标 Ant Dropdown 加 Menu 与 Mantine Menu。触发按钮带 `aria-haspopup="menu"`、`aria-controls` 与随开合变化的 `aria-expanded`，面板是以触发按钮命名的 `role="menu"`。触发按钮沿用 `ActionChrome` 的全部 builder；`trigger(html)` 改用任意节点作触发器，例如头像，节点放进一个无按钮样式的 `<button>`，自身不能再含可交互元素，菜单文字改作 `aria-label`。`MenuPlacement` 取 `BottomStart`、`BottomEnd`（默认）、`TopStart`、`TopEnd`，写进 `data-placement`；支持 anchor positioning 的浏览器里顶层面板在任何视口宽度下都与锚点浮层一样 `position: fixed` 锚定 `.kxed-menu`，贴视口边时翻到触发器另一端或另一侧，子菜单贴父面板外侧，视口不超过 40rem 时子菜单盖在父面板上；不支持时不做视口避让，其中视口不超过 40rem 时面板与子菜单改为贴视口底部、左右各留 `--kxed-space-4` 展开，子菜单盖在父面板上。默认 key 是触发按钮文字，决定面板 id 与 morph 身份，表格每行一个菜单时用 `key` 区分。`size(Size)` 同时决定触发按钮与菜单项的档位，写在触发按钮与根面板的 `data-kxed-size` 上，子菜单随根面板。

菜单项由 `MenuItem` 构造，`Menu` 上的同名方法是它们的简写：

- `MenuItem::action(Action)` 与 `MenuItem::link(Link)` 只给元素补 `role="menuitem"`、`tabindex="-1"` 与菜单 class，事件、参数、`visible`、`authorize`、`disabled` 与 `requires_confirmation` 的确认弹窗都走 Action 与 Link 自己的渲染路径，没有第二套授权或调用逻辑。被隐藏的项不渲染；禁用的 Action 保留 `disabled`，禁用的 Link 不带 `href` 而带 `aria-disabled="true"`，两者都在方向键漫游中跳过。
- `MenuItem::popconfirm(Popconfirm)` 把危险操作放进菜单并就地确认：`Popconfirm` 的触发按钮成为 menuitem（带 `aria-haspopup="dialog"`），确认面板贴着它弹出，结构化 call 仍只在确认按钮上；授权、`visible` 与禁用沿用 `Popconfirm` 自身。面板打开期间菜单保持打开，匹配动作校验通过的 `message.completed` 同时收起面板与菜单。菜单贴着视口右缘时用 `placement(OverlayPlacement::Start)` 让面板从菜单项左侧弹出；不支持 anchor positioning 的浏览器里，视口不超过 40rem 时确认面板与其他锚点浮层一样贴视口底部展开，`placement` 不生效。
- `danger()` 把 Action、Link 或 Popconfirm 换成 `Color::Danger`，菜单以危险色显示；`shortcut(text)` 在右侧显示快捷键提示并写进 `aria-keyshortcuts`，文字按 ARIA 写法给出（如 `Control+Shift+S`），真正的快捷键仍由 `Action::keybinding` 注册。
- `MenuItem::group(label, items)` 渲染成以标题命名的 `role="group"`；`MenuItem::divider()` 是 `role="separator"`，首尾与连续的分隔线在隐藏项被去掉后折叠。
- `MenuItem::submenu(label, items)` 是一层子菜单：触发项是带 `aria-haspopup="menu"` 的 menuitem，子面板是嵌套的 `role="menu"`，`icon(html)` 给触发项加图标。

分组、子菜单与整个菜单在没有可见项时都不渲染，连触发按钮也不出现。

开合归 runtime 的 `kxedMenu` 与 `kxedSubmenu` 组件：点击或 Enter、Space 打开并把焦点放到第一项，触发按钮上的下方向键打开后聚焦第一项，上方向键聚焦最后一项；Escape 收起并把焦点还给触发按钮，Tab 按浏览器顺序离开并收起，点击外部收起。选中菜单项后菜单收起、焦点回到触发按钮；打开确认弹窗的 action 与 Popconfirm 项保持菜单打开，否则弹窗会随面板一起隐藏。子菜单在悬停、点击或右方向键时展开并聚焦第一项，左方向键或 Escape 收起并回到触发项，根菜单收起时子菜单一并复位。菜单项里的弹窗、Drawer 等对话框的 Escape 与 Tab 不会连带收起菜单。

同层菜单项之间的漫游在 browser runtime 的 `menu` 扩展（`data-livecell-menu`）里：上下方向键循环移动、Home 与 End 到首尾、可打印字符跳到下一个以该字符开头的项，Space 激活链接项。扩展只移动焦点，不持有菜单状态。样式由 `plugins/livecell/sdui/assets/menu.css` 随 `Html` 上浮。

`ActionGroup::overflow(n)` 把前 n 个可见 action 平铺，其余收进以分组 chrome 为触发按钮的 Menu；被 `visible` 或 `authorize` 隐藏的 action 不占名额，全部放得下时不渲染菜单。`menu()` 等于 `overflow(0)`，适合表格行操作。设置后 `dropdown` 与 `inline` 不再生效，未设置时 dropdown 形态等于 `menu()`。

```rust
use kxed_livecell_sdui::{Action, ActionGroup, Link, Menu, MenuItem, OverlayPlacement, Popconfirm};
use serde_json::json;

# fn order_menus(id: u64, view: Action, edit: Action, duplicate: Action, delete: Action) {
Menu::make("More")
    .key(format!("order-{id}"))
    .link(Link::make("Open invoice", format!("/orders/{id}/invoice")))
    .item(MenuItem::action(Action::make("duplicateOrder").label("Duplicate").arguments([json!(id)])).shortcut("Control+D"))
    .submenu("Move to", [MenuItem::action(Action::make("archiveOrder").label("Archive").arguments([json!(id)]))])
    .divider()
    .item(MenuItem::popconfirm(Popconfirm::make("deleteOrder").label("Delete").key(format!("delete-{id}")).arguments([json!(id)]).title("Delete this order?").placement(OverlayPlacement::Start)).danger());

ActionGroup::make([view, edit, duplicate, delete]).label("More").key(format!("row-{id}")).overflow(2);
# }
```

### Anchor

`Anchor::make(label)` 是页内目录导航，对标 Ant Design Anchor 与 Mantine TableOfContents。服务端渲染以 `label` 为 `aria-label` 的 `<nav>`，内含 `role="list"` 的列表与 `<a href="#id">`，无 JS 时就是普通片段链接。`AnchorLink::new(id, title)` 是一项，`id` 是目标元素的 id，不带 `#`，`child` 与 `children` 组成嵌套树。`href` 按片段规则做百分号编码，原始 id 写进 `data-kxed-anchor-target`，标题按文本转义。id 为空或含空白、控制字符时，该项连同子项不渲染；没有任何合法项时整个导航不渲染。

- `direction(AnchorDirection)` 取 `Vertical`（默认）或 `Horizontal`，`horizontal()` 是简写。纵向渲染嵌套列表，每项带 `data-depth` 并按层级缩进；横向只渲染顶层链接。
- `variant(AnchorVariant)` 取 `Line`（默认，侧边或底部指示线）、`Filled`（当前项主色填充）、`Light`（当前项浅色底）。
- `offset(px)` 是顶部固定栏高度，点击滚动后目标停在它下方，滚动高亮以同一条线判定；`sticky()` 让目录贴在视口顶部 `offset` 处。
- `active(id)` 给首次渲染的当前项加 `aria-current="location"`；浏览器接管后以滚动位置为准。`key` 决定 morph 身份，默认取 `label`。

滚动高亮与点击滚动在 browser runtime 的 `anchor` 扩展（`data-livecell-anchor`）里。扩展用 IntersectionObserver 观察各目标，取最后一个顶边越过偏移线的段落为当前项；没有段落越过时取第一个，滚到页面底部时取最后一个。点击链接时平滑滚动并扣除 `offset`，`prefers-reduced-motion: reduce` 下直接跳转，再用 `history.replaceState` 写入片段。带修饰键的点击、中键点击，以及目标不在本页的链接，都交给浏览器处理。每次 morph 后扩展按新 DOM 重建观察，不持有跨 morph 的状态。

```rust
use kxed_livecell_sdui::{Anchor, AnchorLink, AnchorVariant};

# fn toc() -> Anchor {
Anchor::make("On this page")
    .offset(64)
    .sticky()
    .variant(AnchorVariant::Light)
    .active("intro")
    .link(AnchorLink::new("intro", "Introduction"))
    .link(AnchorLink::new("usage", "Usage").children([AnchorLink::new("install", "Install"), AnchorLink::new("configure", "Configure")]))
# }
```

## 界面语言

SDUI 自带 `en` 与 `zh-CN` 两份 FTL 目录（`kxed_livecell_sdui::i18n::SOURCES`），组件的缺省文案（分页、空态、确认框、上传与校验提示等）都是 `sdui-*` key，render 时由 `Builtin::text_with(ctx, key, args)` 按 page 的 locale 解析。查找顺序与 runtime 自建提示的 `livecell-*` 相同，只有一条规则，见 [Livecell 内置提示的文案](LIVECELL.md#内置提示的文案)：先查应用目录里 page locale 这一种语言的同名 key，再查 SDUI 内置目录，最后回到英文。应用要换 en 或 zh-CN 的某条 `sdui-*` 文案，或补齐第三种语言，都在这种语言的应用 FTL 里写同名 key，没写的项仍取内置文案。

应用文案编译进一份 `static MESSAGES: LazyLock<Builtin>`（`Builtin::new(&[(locale, FTL), ..])`），只接一处：`LivecellPlugin::with_messages(&MESSAGES)` 在预装 SDUI 文案的目录（`kxed_livecell_sdui::i18n::catalog_builder()`，开了 Fly 时含 Fly 文案）上用 `override_sources` 加入 `MESSAGES.sources()` 并交给 runtime，同名 key 由应用条目替换；源表之间重复定义同一个 key 时 `Builtin::new` 返回 `I18nError::Duplicate`。之后应用文案都从 `MESSAGES` 取：组件标签用 `MESSAGES.label(key)`，错误用 `MESSAGES.message(key)` 带上目录条目，直接要字符串时用 `MESSAGES.text(page, key)`，`page` 的写法见本节末段；runtime 目录里已有同一份源表，render 里的 `ctx.t(key)`、schema 闭包里的 `ClosureCtx::t(key)` 与 `Text::msg(key)` 取到的是同一条文案。

只用组件库内置文案时不需要接线：开了 `sdui` 的 `LivecellPlugin::new()` 缺省装 SDUI（开了 Fly 时含 Fly）内置的 `en` 与 `zh-CN`，`i18n.supported` 写这两种语言即可；`supported` 里有内置目录没有的语言时启动失败，报错写明用 `with_messages` 补这种语言的 FTL。`LivecellPlugin::with_catalog(catalog)` 整份换掉 runtime 目录、不再预装内置文案，只给不开 `sdui` 或要自己组装目录的应用。运行时的协商顺序、`i18n.default_locale` 与 `i18n.supported` 配置与切换端点见 [Livecell 界面语言](LIVECELL.md#界面语言)。

浏览器 runtime 自建的五个提示（page 失效、离开确认、提交超限、命令失败与仍在等待）的 key 是 `livecell-<组>-<项>`，不在 `sdui-*` 目录里，由首次 mount 按同一顺序从 runtime 目录与 engine 内置目录取出、写到 page root，只用 SDUI 的页面不需要接线（`MESSAGES.text` 不负责这组 key）；原地切换语言后文案随 `POST {endpoint}/locale` 的响应一起换。要特化某一处时在更近的祖先上写同名 `data-livecell-*` 属性，规则见 [Livecell 内置提示的文案](LIVECELL.md#内置提示的文案)。

通知关闭键的可访问名是 `sdui-notification-close`（`en` 为 `Close notification`，`zh-CN` 为 `关闭通知`）：`NotificationTheme::renderer()` 收到通知所在 page 的 `Language`，按上面的顺序取，应用目录里写了这一项就用应用的文案；`NotificationTheme::close_label(label)` 设定后对所有 locale 生效。脱离 runtime 直接渲染时，`NotificationTheme::render(records)` 固定取英文，`render_localized(records, page)` 收 `&impl PageLanguage`。只用 runtime 层时 engine 自带的默认渲染器取 `livecell-notification-close`，规则相同。开了 `sdui` 的 `LivecellPlugin` 缺省装 `notification_renderer()`；改主题时把 `NotificationTheme` 设定后的 `renderer()` 交给 `LivecellPlugin::with_notification_renderer`，自定义渲染器用 `NotificationRenderer::new_localized` 取得 `Language`。

取文案的方法只收一种参数 `&impl PageLanguage`：`Builtin::text(page, key)`、`text_with(page, key, args)`、`BuiltinMessage::text(page)`、`RecordError::localized_message(page)`、`Validator::run_localized(state, viewer, operation, page)` 与 `Text::resolve(page)`。`RenderCtx`、`ClosureCtx`、`MountCtx`、`EventCtx` 与 `QueryCtx` 都带着 page 的 locale 与应用目录，`PageLanguage` 对 `&T` 与 `&mut T` 同样成立，所以 render 的值、mount、事件与 query 的 `&mut` 与 schema 闭包收到的引用都写 `MESSAGES.text(&ctx, key)`。ctx 之外只有 `Language` 一种值：`title`、`heading` 这类没有 ctx 的同步方法，组件在 mount 里存一份 `MountCtx::language()`；API handler、Task 与命令的写法见 [Livecell 页面之外的界面语言](LIVECELL.md#页面之外的界面语言)；不需要应用目录时写 `Language::from(locale)`，`Language::default()` 是英文。

数字在服务端格式化，不依赖浏览器 locale。缺省按组件自己的 `precision`、`group_separator` 与 `decimal_separator` 写成固定格式，任何语言下都是同一个字符串。`NumberColumn`、`NumberEntry` 与 `Stat` 调用 `viewer_locale()` 后改按 page 的 locale 格式化，数据来自 `kxed-i18n` 的 ICU4X：

- 数字经 `I18n::format_number(locale, value, precision)` 按语言分组并写小数点，`group_separator` 与 `decimal_separator` 不再生效。
- `currency` 的取值是 ISO 4217 代码（`"USD"`，前后空白忽略）时经 `I18n::format_currency` 按语言的货币格式输出，小数位取币种的标准位数：en 写 `$1,234.50`，zh-CN 写 `US$1,234.50`。取值不是代码（`"¥"`）时把它拼在本地化数字前，负号在符号前。
- `prefix` 与 `suffix` 照常拼接；ICU4X 没有数据的语言按 `en` 输出，规则见 [kxed-i18n 的数字、金额与日期](../plugins/i18n/catalog/README.md#数字金额与日期)。

```rust
use kxed_livecell_sdui::{NumberColumn, Stat};

let revenue = Stat::number("Revenue", 1234.5).currency("USD").viewer_locale();
let amount = NumberColumn::make("amount").currency("USD").viewer_locale();
```

`Builtin::text` 与 `Text::resolve` 的查找顺序不同。`Builtin::text` 对本目录定义的 key 按上面的内置文案顺序取（`kxed_livecell::i18n::builtin_text`），其余 key 交给应用目录。`Text::resolve(page)` 与 `ctx.t(key)` 只取应用目录（`kxed_livecell::i18n::app_text`），沿应用目录的回退链（page locale、默认语言、`en`）查找，查不到时返回 key；要让 `Text::msg` 认 SDUI 内置 key，在 schema 闭包里用 `ClosureCtx::text(&text)`。事件期校验同样按页面语言：`FormState::submit` 与 `Validator::report` 从 `EventCtx` 取语言与应用目录，应用为某种语言改写的 `sdui-rule-*` 进入提交后的字段错误；只有 `Validator::run` 与 `run_as` 不带语言，失败文案固定取 `en`，service 里拿不到页面语言时用它们。

## 设计系统

SDUI、Fly 与第三方组件共用一套设计系统：颜色、阴影、圆角、焦点与主题配色学 Mantine，布局、间距、字阶、动效、交互与反馈学 Ant Design。面向后台、表格、表单与仪表盘这类操作型界面，先保证可扫读、一致与可预期，再谈表现力。唯一来源是 `plugins/livecell/engine/assets/tokens.css`，取值见 [Livecell 主题 token](LIVECELL.md#主题-token)；Paper 设计稿里的 token 与它同名同值。

### Token 分层

| 层 | 内容 | 谁能引用 |
|---|---|---|
| 基础 | `--kxed-<color>-0..9`、`--kxed-space-*`、`--kxed-font-size-*`、`--kxed-line-height-*`、`--kxed-radius-*`、`--kxed-shadow-*`、`--kxed-duration-*`、`--kxed-ease-*` | 只有语义层 |
| 语义 | `--kxed-primary`、`-danger`、`-success`、`-warning`、`-info` 及其 `-hover`、`-light`、`-light-color`、`-text`、`-fg`；`--kxed-body`、`-surface`、`-subtle`、`-border`、`-divider`、`-muted`、`-disabled*`；`--kxed-control-*`、`--kxed-z-*`、`--kxed-motion-*` | 组件只引用这一层 |
| 组件 | `--kxed-button-height`、`--kxed-button-px`、`--kxed-check-size`、`--kxed-switch-width`、`--kxed-pill-height`、`--kxed-input-height`、`--kxed-table-cell-y/x` 等 | 只由 `data-kxed-size` 或 `data-density` 赋值 |

组件 CSS 只引用上表的语义层与组件层 token，不写颜色、高度、4rem 以下的控件宽度、字号、间距、位移、时长与层级的字面量，也不自建 `@keyframes`；哪些写法被拒绝以 [CSS token 检查](#css-token-检查) 的清单为准。

### 尺寸体系

`Size` 是全部组件共用的四档 `Xs`、`Sm`、`Md`、`Lg`，缺省 `Md`，档名与 `data-kxed-size` 的取值一一对应：写成 `data-kxed-size="xs"`、`"sm"` 或 `"lg"`，`Md` 不写属性。组件的 `size` 与同一组件的 `color` 一样收 `impl IntoClosure<Size>`（Modal 与 Drawer 收 `impl IntoClosure<OverlaySize>`），传档位值或按行数据求值的闭包都可以，例如 `Tag::make(..).size(|ctx: &ClosureCtx| ..)`。自定义组件用 `Size::apply(attributes)` 或 `Size::data_value()` 走同一条写入路径，CSS 按属性给组件层变量赋值，不用尺寸 class；Modal 与 Drawer 的宽度阶梯 `OverlaySize` 取其中 `Sm`、`Md`、`Lg` 三档，另加 `Xl` 与 `Full`，没有 `Xs`，取值方法同样叫 `data_value()`，写进 `data-kxed-overlay-size`（`OverlaySize::DATA`）。

控件高度、文字字号（entry 与列的 `text_size(Size)`）与步骤条都取这一套档名；表格行的疏密是另一个维度，用下文的 `TableDensity`；只有像素宽高的参数不叫 `size`（`Image::dimensions(w, h)`、`SemiCircleProgress::width(px)`）。与 Mantine 的对照只写在这里：kxed `Sm` 是 Mantine `xs`，`Md` 是 Mantine 默认的 `sm`，`Lg` 是 Mantine `md`。同一行、同一工具条的控件取同一档；页签、折叠面板标题行与菜单项按下表的四档取高度，树节点这类其余非输入控件只取下表的一档高度，不另造。

`data-kxed-size` 只写在控件与控件宿主上：字段外壳、表格工具条、分页条、SegmentedControl 与 Skeleton 写了它时，宿主里的输入框、筛选与列设置 summary、LightFilter 触发器和没有自身档位的按钮取同一档。Modal 与 Drawer 的宽度、Wizard 步骤条的档位都不传给容器里的控件，面板里的工具条仍按自己的档位与同一行的按钮等高。Tabs、Collapse 与 Menu 是容器，档位因此只写在页签条、标题行与额外操作区、菜单根面板上，不写在外壳上，面板正文里的控件不跟着变档。Card 与 Timeline 的档位改的是外壳自身的内边距与间距，所以写在外壳上；`livecell.css` 在它们的直接子元素上把控件变量重置回 md，正文、底部与条目内容里的控件同样不跟着变档。

`Xs` 与 `Sm` 只差控件高度：读 `--kxed-input-height` 或按钮高度的控件（Button、输入框、SegmentedControl、Chip、DatePicker 日期格、Skeleton 占位、Pagination 与 Tabs 页签）在 xs 高 24，字段内的小按钮随之高 16；其余几何与字号，包括 Badge、Tag、Avatar、Spin、Progress、RingProgress、Descriptions、Rating、Wizard 步骤序号、折叠面板标题行、菜单项、Card、Timeline 以及 Checkbox、Radio 与 Switch，xs 与 sm 同档。

| 控件 | sm | md（缺省） | lg | 圆角 | 字号与行高 | 说明 |
|---|---|---|---|---|---|---|
| Button、ActionGroup 触发器、工具条按钮、筛选 summary、LightFilter 触发器 | 30 | 36 | 42 | `--kxed-radius` 4 | sm 12、md 14、lg 16，行高 1，字重 600 | 高度读 `--kxed-control-height-*`，左右内边距读 `--kxed-button-px-*`；xs 是 24。筛选 summary 与 LightFilter 触发器读所在工具条的 `--kxed-input-height` 与 `--kxed-button-px`，按下与按钮一样深一级并下移 1px |
| TextInput、Select、Textarea 最小高、DatePicker、NumberInput、TagsInput 外壳、TreeSelect、Autocomplete、Cascader、ColorInput、PinInput 方格、表格搜索、OptionsSearch、账户表单输入 | 30 | 36 | 42 | 4 | sm 12/20、md 14/22、lg 16/24 | `box-sizing: border-box`，高度读 `--kxed-input-height`（字段外壳或工具条的 `data-kxed-size` 给出），不靠 padding 凑，左右内边距读 `--kxed-input-px` |
| DatePicker 月历的日期格子、月份与年份格子、标题与导航按钮 | 30 | 36 | 42 | 4 | 14 | 最小高读所在字段外壳的 `--kxed-input-height`，与触发框同档；xs 是 24。面板宽是七个日格（字段高度加格内边距）加面板内边距，至少 17.5rem，不随整行宽的触发框拉伸 |
| SegmentedControl（含主题切换） | 30 | 36 | 42 | 外壳与指示块 4 | 同输入 | 外壳内边距 4，选项高等于 control-height 减 8 |
| 字段标题 label | - | - | - | - | 14/22，字重 500，三档不变 | 与 Ant Form 一致，字段档位只改控件本身；hint、说明与错误固定 12/20 |
| Checkbox、Radio、表头全选、Cascader 与 Tree 勾选 | 16 | 20 | 24 | 4 / 50% | 选项文字与 Checkbox、Toggle 旁的 label 同输入 | 边长读 `--kxed-check-size`，随所在字段的 `data-kxed-size`，不在字段里时取 md；勾宽是边长的 1/4、勾高与半选横线是 1/2，几何以 `input.kxed-checkbox` 为准；菜单内的紧凑场景显式取 sm |
| Switch 轨道 | 32×16 | 38×20 | 46×24 | pill | - | 宽读 `--kxed-switch-width-*`，高读 `--kxed-check-size-*`，拇指等于轨道高减 `--kxed-space-1`；与 Checkbox 的档位只在 `plugins/livecell/engine/assets/components.css` 定义 |
| Badge、Tag、Pill、计数徽章、TagsInput、Cascader 与 TreeSelect 的已选项 | 18 | 22 | 26 | `--kxed-radius-pill` | 12（lg 14），字重 600 | 左右内边距 6 / 8 / 12，xs 与 sm 同档；Badge 与 Tag 同读 `--kxed-pill-*`，几何只在 `components.css` 定义一份；字段里的已选项不写 `data-kxed-size`，随字段外壳的档位 |
| Avatar | 26 | 38 | 56 | 50%（`square()` 4） | sm 12、md 14、lg 20 | `--kxed-avatar-size-*`，xs 与 sm 同档；`UserMenu` 触发器上的头像取 sm |
| Spin 加载环 | 22 | 36 | 44 | 50% | - | `--kxed-spin-size-*`，环宽是边长的 1/8，xs 与 sm 同档 |
| Progress 线型轨道 | 4 | 8 | 12 | 4 | - | 轨道高读 `--kxed-space-1/2/3`，xs 与 sm 同档 |
| Progress 环形与仪表盘、RingProgress | 80 | 120 | 160 | - | 中心文字 20 | 外框宽读 `--kxed-ring-size-*`，xs 与 sm 同档 |
| Descriptions 无边框条目间距（行/列） | 8/16 | 16/24 | 24/32 | - | - | 只在无边框时生效，xs 与 sm 同档；带边框的格子用 `density(TableDensity)` |
| Chip | 30 | 36 | 42 | pill | 同输入 | 对标 Mantine Chip，高度读 `--kxed-input-height`，与同档输入框同高，可以和它们放在同一行；单个 Chip 的药丸是字段 label，与 ChipGroup 的每一项同档同字号，说明与错误在药丸外另起一行，校验失败时未选中的药丸换危险色边框 |
| Rating 星号 | 16 | 20 | 24 | - | 字号即星号边长 | `--kxed-rating-size` 取 `--kxed-font-size-md/lg/xl`，xs 与 sm 同档；与控件档位一样写在带 `data-kxed-size` 的元素自身，最近的一层生效 |
| Skeleton 按钮与输入占位 | 30 | 36 | 42 | 4 | - | 读 `--kxed-input-height`，与替代的控件同高；xs 是 24 |
| Pagination 页码 | 30 | 36 | 42 | 4 | 14 | 页码、每页条数下拉与跳页输入取同一档，xs 高 24、间距与 sm 同档；表格底栏统一 sm |
| 图标按钮（关闭、页签关闭与新增、Tag 移除、清空） | 22 | 28 | - | 4（Tag 内 50%） | - | `--kxed-icon-button-*`；Tag 移除取 xs 18，页签关闭与清空取 sm，其余取 md，没有 lg 档 |
| 字段内的小按钮：Repeater、KeyValue 与 Builder 的条目按钮，上传文件行的动作，PasswordInput 显示键 | 22 | 28 | 34 | 4 | 同输入，字重 600 | 高度是所在字段外壳的 `--kxed-input-height` 减 `--kxed-space-2`，字号读 `--kxed-input-font-size`，随字段的 `size` 变化；xs 是 16 |
| Tabs 页签 | 30 | 36 | 42 | 顶部两角 4 | sm 12、md 14、lg 16，行高 1 | 高读 `--kxed-control-height-*`，与同档按钮同高，xs 是 24；横向内边距 sm 12、md 16、lg 24，xs 8；底线 2px，定义只在 `tabs.css` |
| 下拉菜单项 | 30 | 32 | 40 | 4 | sm 12/20、md 14/22、lg 16/24，字重 400 | md 读 `--kxed-row-height-dense`，sm 读 `--kxed-control-height-sm`，lg 读 `--kxed-row-height-default`，xs 与 sm 同档；纵向内边距是行高与文字行盒之差的一半，横向 12；分组标题固定 12/20，随行高取内边距 |
| Combobox 选项、Transfer 行 | - | 32 | - | 4 | 14/22，字重 400 | `--kxed-row-height-dense`，纵向内边距 5、横向 12 |
| 树行 | - | 32 | - | 4 | 14/22，字重 400 | `--kxed-row-height-dense`，横向内边距 8，缩进与展开键另算 |
| Slider | 16 | 20 | 24 | 拇指 50%、轨道 pill | - | 拇指边长读 `--kxed-check-size`，随所在字段的 `data-kxed-size`，轨道高是拇指的 3/10；已选段渐变在 `dir="rtl"` 下从右画 |
| 侧边导航项 | - | 40 | - | 4 | 14/22 | `--kxed-row-height-default` |
| 表格行内操作 | - | 22 | - | 4 | 14 | `--kxed-control-height-compact` 的 subtle 按钮（`Variant::Ghost`），不撑高行；空态与读取失败里的动作（如重试）在 `.kxed-table-state-actions` 里，按按钮自身档位显示 |
| Wizard 步骤序号 | 24 | 32 | 40 | 50% | sm 12、md 14、lg 16 | `--kxed-step-icon`，xs 与 sm 同档 |
| 折叠面板标题行 | 30 | 32 | 40 | 外框 md 8 | sm 12/20、md 14/22、lg 16/24 | md 读 `--kxed-row-height-dense`，sm 读 `--kxed-control-height-sm`，lg 读 `--kxed-row-height-default`，xs 与 sm 同档；额外操作区与标题行同高 |
| Card 头部最小高 / 内边距 | 40 / 12 | 48 / 16 | 56 / 24 | md 8 | 标题 sm 14/22、md 16/24、lg 20/28 | 头部按 border-box 读 `--kxed-card-header-height-sm/md/lg`，外框含 1px 底边正好是 40/48/56，上下内边距 0、内容垂直居中，左右内边距读 `--kxed-space-3/4/5`，xs 与 sm 同档；extra、正文、底部与分区里的控件不变档，extra 里的 md 按钮（36）在 sm 头部 39 的内容区里也放得下，各档带不带 extra 头部同高；标题单行，超长时截断成省略号，全文写进 `title` 属性，卡片的列宽下限为 0，长标题不把卡片撑宽 |
| Timeline 圆点 | 16 | 20 | 24 | 50% | sm 12/20、md 14/22、lg 16/24，时间标签 sm 与 md 12、lg 14 | 圆点读 `--kxed-timeline-bullet-size-sm/md/lg`，条目最小高读 `--kxed-row-height-dense/default/comfortable`，条目间距 16/24/32，xs 与 sm 同档 |
| Modal | 380 | 440 | 620，xl 780 | md 8 | - | 内边距 24，shadow-xl，与 Drawer 共用宽度阶梯 |
| Drawer | 380 | 440 | 620，xl 780，full | 0 | - | 头部最小高 60（`--kxed-drawer-header-height`），按 border-box 计算，外框含上下 16px 内边距，28px 的关闭键正好放下 |

按下反馈全库一致，读 `tokens.css` 的 `--kxed-press-shift` 与 `--kxed-press-tint`：Button、筛选 summary 与 LightFilter 触发器深一级并下移 1px；图标键（关闭、清空、折叠）、账户与租户触发器、分页页码、页签、SegmentedControl 选项、日期触发器与日历格、条目内的小按钮同样下移 1px 并叠一层文字色底；菜单项、选项、Transfer 行、树行、导航项与折叠面板标题这类条目行只叠底色，不位移。禁用、只读、`aria-disabled` 与当前页码、已选分段不响应：ToggleButtons、Chip、SegmentedControl 选项与 Transfer 行的禁用写在里面的 input 上，规则按 input 排除，ToggleButton 的叠底画在可见的按钮 span 上；禁用与只读的日期字段的日期触发器带 `disabled`，打不开日历。位移的过渡与 Button 同档（`--kxed-duration-fast`、`--kxed-ease-out`，减少动态效果时为 0），按下与松开都平滑；定义集中在 `buttons.css`。SegmentedControl 选项不取这组过渡：指示块的底色、文字色与阴影在选中和取消时都按 `--kxed-duration-mid` 与 `--kxed-ease-in-out` 过渡，位移的 fast ease-out 过渡追加在 `segmented.css` 的同一条 `transition` 里。

数值单位都是 px，CSS 里一律写 token。行内 style 同样不写几何字面量：圆形图片这类形状用语义 class（`ImageEntry::circular` 写 `kxed-infolist-image-circle`，读 `--kxed-radius-pill`）。

表格行高由密度决定，不读 `--kxed-row-height-dense/default/comfortable`，那组 32/40/48 只给菜单项、选项、导航项这类非表格行。三档密度与 `TableDensity` 一一对应，只在 `table-view.css` 经 `data-density` 定义一次，同样用于 Descriptions、List 与 Tree；表格元素总是写 `data-density`。

| `TableDensity` | `data-density` | cell 内边距（纵/横） | 行高（含 1px 分隔线） | 用途 |
|---|---|---|---|---|
| `Small` | `small` | 8/8 | 39 | 嵌套表、侧栏表 |
| `Middle`（缺省，`TableDensity::default()`） | `middle` | 12/8 | 47 | 后台列表，Fly 列表页 |
| `Large` | `large` | 16/16 | 55 | 内容稀疏的独立表 |

URL 的 `<表>_density` 与密度下拉只认这三个取值。Table、List 与带边框的 Descriptions 都用 `density(TableDensity)`。控件尺寸不随密度联动：small 密度的嵌套表或侧栏表写 `toolbar_size(Size::Sm)`，工具条里的搜索框、筛选与列设置 summary、LightFilter 触发器、下拉与放进 `toolbar(..)` 的按钮一起取 sm；按钮显式写了 `size(..)` 时保留自己的档。

### 间距与字阶

| 场景 | 取值 |
|---|---|
| label 与控件、label 与说明 | `--kxed-space-1`（4） |
| 纵向相邻的字段 | `--kxed-space-4`（16） |
| 行内选项之间 | `--kxed-space-3` 或 `--kxed-space-5` |
| 按钮组、工具条里的控件之间 | `--kxed-space-2`（8） |
| 卡片、Widget、列表卡片内边距 | `--kxed-space-4`，头部最小高 48（`--kxed-card-header-height-md`）；Card 的 sm 与 lg 档见尺寸表 |
| 表单 Section、Fieldset、查询区、Modal、Drawer 内边距 | `--kxed-space-5`（24） |
| 区块之间、页头与页体、桌面页边距 | `--kxed-space-5`，窄屏页边距 `--kxed-space-4` |

字号只取 `--kxed-font-size-xs`（12，辅助与标签）、`sm`（14，正文、控件与表格）、`md`（16，区块标题）、`lg`（20，页面标题）、`xl`（24，指标数值），`h2` 与 `h1` 只用于结果页。字重只用 400、500、600：按钮、表头与徽章 600，名称列与选中页签 500。1px 只用于描边。

### 颜色、圆角、阴影与焦点

`Button`、`Action` 与 `Link` 缺省都是中性的 `Color::Default`，只有显式写 `primary()` 或 `color(Color::Primary)` 才是主色；一个按钮区最多一个主按钮。variant 的 hover 与按下：default 与 outline 的 hover 是 `--kxed-default-hover`，表格行 hover 取同值，键盘焦点落在行内控件上时整行同样取这个底色；选中行是 `--kxed-primary-light` 底加 `--kxed-primary-light-color` 文字，悬停或聚焦时换成 `--kxed-primary-light-hover`，不被 hover 底色盖掉；按下比 hover 深一级并下移 1px。`Link` 有两种外观：缺省是文字链，正文里显示主色文字，hover 出下划线，不带尺寸与 variant；`.button()` 换成 `Button` 的同一套 class（`kxed-button`、尺寸、variant 与颜色），几何、hover、按下与焦点都与按钮一致，用于按钮区、结果页与空态操作区里的导航入口。尺寸与 variant 只属于按钮外观，`size`、`variant`、`outlined`、`ghost` 与 `light` 都隐含 `.button()`。

| 表面 | 圆角 | 阴影 |
|---|---|---|
| 控件、Popover、Menu、Combobox、Notification、Tooltip | 4 | 贴地无阴影；浮层 shadow-md；Notification shadow-lg |
| Card、Widget、列表卡片 | md 8 | shadow-xs |
| 查询区、表单 Section、Fieldset、折叠面板、Fly 详情纸面、Stat 指标卡 | md 8 | 无 |
| Modal、会话过期弹窗 | md 8 | shadow-xl |
| Drawer | 0 | shadow-xl |

上表 Card 一行与查询区一行的表面外框，带边框 List、Repeater 与 Builder 条目、上传文件行、Infolist 对象数组条目这类条目卡片的外框，侧栏右缘、侧栏底部与顶栏底线，页头与表单动作条的分隔线，账户页与卡片内的分隔线，Markdown 正文的标题线、表格线与 `hr`，以及 Tabs、二级导航、line 形态 Anchor 与导航式 Wizard 的底线轨道都用 `--kxed-divider`；`--kxed-border` 只给输入框、按钮、Popover 与 Menu 这类控件和浮层的外框。

所有非文本控件聚焦时显示 `--kxed-focus-outline`（2px 主色实线）并偏移 `--kxed-focus-offset`，缺省规则在 `plugins/livecell/engine/assets/livecell.css`，覆盖 button、链接（含文字链）、summary、勾选类 input 与带 `tabindex` 的元素，不挂 Fly 也生效。它包在 `:where()` 里，特指度为 0，组件自己的焦点规则总能覆盖它：会裁切内容的容器里（菜单项、页签、树行、通知关闭键、导航项）改用 `--kxed-focus-offset-inset`。文本类输入与原生 select 只在外框换主色边框，不再叠加 outline：套 `.kxed-input-wrap` 的看 `:focus-within`，外框画在自身的（工具条与分页条的下拉、表格搜索框、选项搜索框、Autocomplete 与 TreeSelect 这类选择器的输入框、KeyValue 输入框、PinInput 格子）看 `:focus`，不用 `:focus-visible`，否则鼠标点开的 select 没有反馈；这组选择器只在 `livecell.css` 写一次。

### 层级

层级只用 `--kxed-z-*`：吸顶 `sticky`、Panel 顶栏 `topbar`、窄屏侧栏 `sidebar`、Modal 与 Drawer `overlay`、全部锚点浮层 `dropdown`（含 Modal 与 Drawer 里的下拉）、通知 `notification`、Tooltip `tooltip`、会话过期提示 `expired`。层级只决定谁压住谁，越不过祖先的 overflow 裁切，所以能放子 schema 的容器都不裁切内容：Modal 的滚动在视口大小的根上、面板不裁切，里面的下拉与锚点浮层能伸出面板完整显示；Drawer 整块面板滚动、标题栏与操作区吸在两端，下拉能伸出正文区，随面板滚动可达；Card、Collapse 与 RichText 的圆角由首尾分区自己画，不靠 `overflow: hidden`；带边框的 Infolist 外框是直角，首行条目的 Tooltip 伸出上边框。

必须滚动的区域是声明了 `max_height`、`scroll_x` 或固定列的表格，以及 48rem 以下横向滚动的全部表格：格子里的菜单、确认弹窗、Popover 与 Tooltip 在支持 CSS anchor positioning 的浏览器里改为锚定触发器的 `position: fixed`，越过滚动区完整显示，触发器滚出可视区时一起隐藏；不支持的浏览器保留绝对定位，浮层在滚动区内滚动可达，40rem 以下按锚点浮层的窄屏规则贴视口底部展开。一个组件内部在同一叠放上下文里排先后（例如表格的固定列、表头与遮罩）时可以写 0 到 9 的数字，需要时在容器上加 `isolation: isolate` 隔开；任何要压住别的组件的层都取 token。

吸顶容器（表格固定格、`ActionBar` 的吸底条、`Affix`）自成叠放上下文，里面动作的 Modal 虽是 fixed 层也越不出它的层级。Modal 显示期间（含离场过渡）这个容器抬到 `overlay`，遮罩因此盖得住 Panel 顶栏与固定表头，通知仍在 Modal 之上。Panel 页面的通知栈从顶栏下沿起排，不压住顶栏右端的用户菜单与主题切换；40rem 以下通知栈在视口底部。

### 动效

关键帧与 class 对的定义在 [Livecell 主题 token](LIVECELL.md#主题-token) 后的表里，组件只引用那里的名字。各交互的取法：

| 交互 | 进入 | 离开 | 写法 |
|---|---|---|---|
| Modal | 面板与遮罩 slow ease-out-circ 淡入，面板从 0.96 放大 | mid ease-in-back 反向 | `kxed-modal-enter`、`kxed-modal-leave` 与 `kxed-modal-hidden`；runtime 自建的离开确认与提交超限对话框挂同一组 class，`transitionend` 后移除，时长为 0 时直接移除 |
| 会话过期提示 | 与 Modal 同档淡入，面板从 0.96 放大 | 不离开，出口是重新加载 | `@starting-style` |
| Drawer | slow ease-out 从所在边滑入，遮罩淡入 | slow ease-in 向同侧滑出 | `kxed-drawer-enter`、`kxed-drawer-leave` 与 `kxed-drawer-hidden` |
| Popover、Popconfirm、HoverCard | mid 淡入加缩放，原点指向触发器，从右到左书写时左右两向随之对调 | fast | `kxed-motion-zoom-*` |
| 下拉、菜单与选择器面板 | mid 从触发边展开 | fast 收回 | 面板由 `hidden` 改为 `x-show` 加 `kxed-motion-slide-*`；Mentions 的显隐只由服务端的 `hidden` 决定，用同档的 opacity 与 scaleY 过渡、`@starting-style` 与 `display` 的 `allow-discrete` |
| 侧栏可折叠导航分组 | mid 从分组头向下展开 | fast 收回 | 条目列表 `x-show` 加 `kxed-motion-slide-*`，与下拉同一对 |
| 窄屏侧栏 | 侧栏 mid 从所在边滑入，遮罩 mid 淡入 | 侧栏同档滑出，遮罩 mid 淡出 | 侧栏是 panel.css 的 `transform` 过渡；遮罩 `x-show` 加 `kxed-motion-fade-enter` 与 `kxed-motion-fade-leave` |
| Tooltip | fast 淡入加缩放，开与关各延时 `--kxed-delay-hover-open/close` | fast 淡出加缩放，与进入对称 | `kxed-motion-zoom-*`，与 Popover 同一对，时长两头都是 fast |
| 通知 | mid ease-out 从右侧滑入，40rem 以下自下而上 | 反向播放 `kxed-fade` 淡出（mid，屏幕上是 in 曲线），mid ease-in 收拢高度 | 进入用 `@starting-style`；morph 删除带 key 的通知前先写 `data-state="leaving"`，`animationend` 后再移除，时长为 0 时由 morph 直接移除 |
| Alert 关闭 | - | mid ease-in 淡出并收拢高度，与通知的收拢同一条曲线 | `x-transition` 的 leave |
| Spoiler 展开与收起 | mid 从折叠高度展开到内容高度 | 同档收回折叠高度 | `max-height` 在 `--kxed-spoiler-max` 与 `max-content` 之间过渡，`interpolate-size: allow-keywords` 渐进增强 |
| Collapse、Accordion、Section、JsonView 展开，表格工具条的列设置与筛选面板 | mid 高度从 0 到 auto，箭头同步旋转 | 同档反向 | `::details-content` 加 `interpolate-size: allow-keywords` 渐进增强 |
| Repeater 与 Builder 条目折叠 | mid ease-in-out 高度从 0 到 auto 并淡入 | 同档反向 | 条目体 `x-show` 加 collections.css 的 `kxed-item-body-enter`、`kxed-item-body-leave` 与 `kxed-item-body-hidden`，`interpolate-size: allow-keywords` 渐进增强，只在过渡中裁切 |
| Tree 展开与收起 | 新插入的子层用 `kxed-slide` 从 `--kxed-motion-scale-y-from` 纵向展开，mid ease-out-quint，箭头同步旋转 | 子层 fast 反向播放 `kxed-slide` 并 ease-in 收拢高度，箭头同档旋转回位 | 子层只在展开时由服务端渲染；browser `tree` 扩展在 morph 前记下展开节点的子层，morph 后节点仍在且已收起时把子层放回原处，写 `data-state="leaving"` 与 `inert`，键盘漫游跳过它，`animationend` 后移除，时长为 0 时直接移除；离场中再次展开时 morph 复用这一层 |
| Tabs | 指示条 slow 滑到新页签，面板 fast 淡入 | 旧面板直接隐藏 | 单独的指示条元素读 `--kxed-ink-left` 与 `--kxed-ink-width` |
| 按钮 hover 与按下 | fast，ease-out | - | `transition` 含 background-color、border-color、color 与 transform |
| 按钮忙碌 | 往返超过 `--kxed-delay-busy` 才显示旋转指示，边长随按钮尺寸：xs 与 sm 取 `--kxed-icon-size-sm`，md 取 `--kxed-icon-size-md`，lg 取 `--kxed-icon-size-lg` | 结束立即恢复 | runtime 写 `aria-busy`，见 [LIVECELL 委托属性](LIVECELL.md#alpine-csp-子集) |
| 表格刷新与页面导航 | 超过 `--kxed-delay-busy` 后遮罩 mid 淡入；导航只显示顶端进度条 | 立即消失 | `data-kxed-busy` 加 `transition-delay: var(--kxed-delay-busy)` |
| 新增与删除记录 | 新行 primary-light 底色在 slow 内淡回透明一次 | 删除的行直接移除 | 新行带 `data-livecell-added`；删除的行不在服务端新渲染的 HTML 里，浏览器分不清删除与换页、筛选，因此不做离场，删除结果由通知交代 |
| 拖拽排序 | 被拖行透明度 0.5，落点画 2px 主色线 | drop 后立即消失 | `data-kxed-dragging` 与 `data-kxed-drop-position`，表格与树共用 |
| 页面导航转场 | 不做 | - | Ant「高效」原则 |

浮层的缩放原点与下拉的展开边按服务端写的 `data-placement` 固定。支持 anchor positioning 的浏览器在贴视口边时按 `position-try-fallbacks` 把面板翻到触发器另一侧，CSS 读不到实际选用的 fallback，翻转后开合动画仍从原侧的边展开；Popover、Popconfirm、HoverCard、Tooltip、下拉与菜单都受这条限制，位置本身正确，只是动画方向与触发器相反。

进入与离开成对，进入取 ease-out 一族、离开取 ease-in 一族，离开与进入同档或快一档；方向说明来源，Drawer 从所在边进出，下拉从触发边展开；只动 opacity、transform 与受控高度，表格列宽的过渡保留。服务端直接删除的节点做不到 leaving 状态时保持直接移除，不做半截动画。系统开启减少动态效果时只靠 token 归零，组件不写 `animation: none !important`，旋转指示以 1.6s 慢转保留，加载态仍可辨认。

### 交互状态

每个可交互组件按下表列出适用的状态，每一项都有样式与 ARIA：

| 状态 | 规则 |
|---|---|
| hover | default 与 outline 用 `--kxed-default-hover`，行用同值，`--kxed-duration-fast` |
| active | 按钮、表格工具条的筛选与列设置 summary、LightFilter 触发器下移 1px，底色深一级；其余可点控件与条目行的按下反馈见尺寸表后的说明 |
| focus-visible | 见上文焦点规则 |
| disabled | 只用 `--kxed-disabled`、`--kxed-disabled-color`、`--kxed-disabled-border` 与 `cursor: not-allowed`，不降透明度；颜色变体、选中与 hover 规则都不盖过禁用态，按钮的每种 variant 与颜色（含 `Color::Default`）禁用时都是 disabled 底、disabled 边框与 disabled 文字 |
| readonly | 控件外框只换 `--kxed-readonly` 底色，文字色、边框与焦点环不变，控件仍可聚焦与选中复制；不出 hover 换色与可点光标。浏览器不认 checkbox、radio、select、range 与 color 的 `readonly`，Checkbox、CheckboxList、Toggle、Radio、ToggleButtons、原生 Select、Slider、SegmentedControl、Chip、ChipGroup 与 ColorPicker 只读时因此渲染为 `disabled` 加 `data-kxed-readonly="true"`（ARIA 属性见表下），不带 `data-livecell-bind` 与 `data-livecell-restore`，点击与键盘都改不了值，也不进 Tab 顺序，外观见表下。原生输入框读 `[readonly]`，Cascader 与 TreeSelect 的触发器读 `aria-readonly="true"`，RichText 的编辑区读 `aria-readonly="true"`（禁用时是 `aria-disabled="true"`）；RichText 与 Markdown 的工具栏按钮在只读与禁用时一样带 `disabled` |
| busy | `aria-busy` 加 `aria-disabled`，不设原生 `disabled`，往返超过 `--kxed-delay-busy` 才有视觉变化；hover 与按下都不换底色 |
| selected | primary-light 底加 light-color 文字；页签 2px 主色底线、字重 500；分页当前页是主色 filled |
| invalid | 外框 `--kxed-danger`，输入文字与占位符保持原色；Checkbox、Radio 与 Switch 在未勾选时换边框，Switch 即轨道边框；字段下方 12px `--kxed-danger-text`，控件带 `aria-invalid` 与指向错误的 `aria-describedby` |
| loading | 首屏用 Skeleton，占位尺寸等于真实内容；已有数据时局部遮罩加 `aria-busy`，不清空旧数据，布局不跳动 |
| empty、filtered-empty、error、forbidden | 分开渲染：首次使用给新建动作，筛选为空给清除筛选，读取失败给重试，无权给返回路径 |

只读的选择类控件保留勾选与选中态，未勾选的方框与选项、关闭的 Switch 轨道、Slider 未填充的轨道与 SegmentedControl 的底槽换 `--kxed-readonly` 底色，可搜索 Select 的选项按钮一律禁用。自定义字段的选择类控件用 `PreparedField::choice_control_attributes` 得到同样的属性。

只读的选择类控件里，checkbox、switch、select 与 slider 另带 `aria-readonly="true"`；ARIA 不允许 radio 与 color 带它，这两种不带。自定义字段给 `choice_control_attributes` 传控件种类 `ChoiceControlKind`，带不带由框架按种类决定，对照表见 [LIVECELL-COMPONENT 3.4](LIVECELL-COMPONENT.md#34-控件属性与-wrap)。

禁用的 SegmentedControl 底槽换 `--kxed-disabled`，选中项不再是凸起的指示块，改为 disabled 底加 `--kxed-disabled-border` 内描边；只禁用单个选项时底槽不变。可搜索 Select 的选中项在悬停时保持 primary-light 底，与 Cascader、TreeSelect 和日历一致。

可访问性底线：正文对比度不低于 4.5:1，图形状态标记不低于 3:1；状态不只靠颜色；纯图标按钮带 `aria-label` 与 tooltip。

### 新组件检查清单

1. 先查 Mantine 有没有同名组件，Rust 类型名沿用 Mantine 或 SDUI 已有的叫法，不加「Ant」前缀。
2. 能放进一行工具条的控件接入 `Size`，高度只读 `--kxed-control-height-*`；非输入控件只取尺寸表里的高度。
3. 间距只用 `--kxed-space-*`，字号与行高只用 font-size、line-height token，字重只用 400、500、600。
4. 颜色只引用语义 token，暗色由 `light-dark()` 得到；圆角与阴影按表面类型取值；层级只用 `--kxed-z-*`。
5. 列出交互状态表里的适用项，每项都有样式与 ARIA；禁用不用透明度表达。
6. 有开合的组件进入和离开都写，引用动效 class 对与 token，不新建 `@keyframes`。
7. 判断加载、空、错误、无权四态是否适用，各自给出下一步动作。
8. 表达式只用 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)；样式是普通 CSS 加语义 class，不新增与现有组件重名的 class。
9. 补 Rust 渲染用例（属性、ARIA、`data-kxed-size`）与 e2e 用例（计算尺寸、亮暗两种配色与移动视口下无溢出、axe 无违规）。
10. Paper 组件页按三档尺寸 × 状态矩阵画一张，另画一张动效卡，颜色与尺寸全部引用 token。

### CSS token 检查

`cargo xtask code-shape` 逐行扫描 `plugins/livecell/` 下 engine、sdui、fly 三处 `assets/` 的 CSS，`tokens.css`、`motion.css` 与 `assets/vendor/` 除外，先去掉注释，再按声明判定，下列任一项命中即失败：

- 任何声明的值里出现十六进制颜色。
- `height`、`min-height`、`max-height` 与对应的 `block-size` 写 rem 字面量。
- margin、padding、gap、inset 与四个方位偏移写非零的 rem 字面量，阶梯上的值也算：间距读 `var(--kxed-space-*)`，负值写 `calc(-1 * var(--kxed-space-*))`。
- 宽高（`width`、`height`、`inline-size`、`block-size` 及其 min 与 max）写非零的 em 字面量：图标与键帽这类随字号的几何读 `--kxed-icon-size-*` 或 `tokens.css` 的组件 token；`letter-spacing` 与 `text-underline-offset` 的 em 不算尺寸。
- `width`、`inline-size` 及其 min 与 max，以及任何自定义属性，写小于 4rem（阶梯顶端）又不在阶梯上的 rem。这一档是勾、轨道、图标与圆点这类控件几何，要加成 `tokens.css` 的组件 token；4rem 及以上是面板、浮层与列的容器宽度。
- `transform`、`translate` 与 `vertical-align` 写非零的 rem 或 em 字面量：折角回拉、行内色块下沉这类光学对齐的位移读 `--kxed-space-*` 或 `tokens.css` 的组件 token（如 `--kxed-chevron-nudge`、`--kxed-inline-icon-baseline`）；百分比、`1px` 的按压位移与 `transform-origin` 不算。
- `font-size` 去掉自定义属性名后仍有非零数字：rem、em、px、百分比与 `calc` 里的倍数都算字阶之外的字面量，字号读 `--kxed-font-size-*` 或组件 token（如 `--kxed-rating-half-size`）。
- `transition`、`animation` 及其 duration、delay 写非零的 s 或 ms；`z-index` 写大于 9 或小于 0 的数字；出现 `@keyframes`。
- `calc`、`min`、`max` 或 `clamp` 里把无单位 token（`--kxed-line-height-*`、`--kxed-font-weight-*`、`--kxed-z-*`、`--kxed-motion-scale-*`）构成的项与长度或未知类型的项相加减。

最后一条拦的是浏览器不报错的失效：number 与 length 相加减时整条声明在计算值阶段按 `unset` 处理，padding 与 margin 归零；与长度运算要读 `--kxed-line-box-*`，或先乘字号。命中即失败并写出文件与行号。规则在 `tools/xtask/src/code_shape/css_tokens.rs` 与 `css_calc.rs`，正反用例在同目录的 `css_tokens_tests.rs` 与 `css_calc_tests.rs`。

## 样式与资产

组件使用普通 CSS 文件、语义 class 或 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。`Style` 与 `Script` 随 `Html` 交给 runtime 去重和安装，详见 [资产交付](LIVECELL.md#资产交付)。

只有部分字段用到的样式随字段 HTML 一起交付，页面不必手动引入：`Slider` 带 `plugins/livecell/sdui/assets/slider.css`，`Repeater` 与 `KeyValue` 带 `plugins/livecell/sdui/assets/collection.css`。`KeyValue` 每行的上移、下移与删除按钮收在同一个 `kxed-key-value-actions` 格子里，行首与行尾的列数因此一致。`FileUpload` 的删除按钮另带 `kxed-file-delete`，以危险色与其他文件操作区分。

### 配色与对比度

默认主题的文字与实心配色在亮暗两套方案下都满足 WCAG 2.1 AA。取档规则沿用 Mantine autoContrast：

- 文字色是 `tokens.css` 的 `--kxed-<色>-text` 与 `--kxed-<语义>-text`。亮色取在白底和 10% 浅底上对比度都不低于 4.6 的最浅一档，9 档仍不够时在 9 档上混黑（teal、green、lime、yellow、orange）。暗色取 3 或 4 档。
- 实心底取白字对比度不低于 4.5 的最浅一档：primary 为 blue-8，danger 为 red-8，info 为 cyan-9。green、lime、yellow、orange 没有这样的档，保留 6 档并改用 gray-9 深色字。
- 弱化文字 `--kxed-muted` 是 gray-6 与 gray-7 按 40:60 混合，暗色取 dark-1。

`Color::text_var()` 返回写作文字色时用的值，`Color::css_var()` 返回图形色。统计卡、infolist entry 与表格列的 inline `color` 用前者；SVG stroke、图表序列与开关轨道用后者，适用非文字 3:1 的要求。`Color::custom(..).with_var(..)` 注册的颜色默认把同一个值当文字色，需要单独的文字档位时调用 `with_text`。`css_color` 白名单里的自定义 hex 只有一个值，无法同时满足亮暗两套底色上 4.5 的文字对比度，应画在图标等图形上，状态文字用语义色。

这些要求由 `browser-regression` 门禁在真实 Chrome 里用 axe-core 逐页检查，见[贡献指南的本地门禁](../CONTRIBUTING.md#本地门禁)。
