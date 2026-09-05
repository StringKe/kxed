# kxed-livewire-sdui

`kxed-livewire-sdui` 是 Server-Driven UI (SDUI) framework 的 schema 层：`Schema` 声明契约、字段、布局、动作与 `ElementKind` 主题槽位。它依赖组件 runtime 层 `kxed-livewire`，不依赖 `kxed` facade 或 Fabric。

```toml
[dependencies]
kxed-livewire-sdui = "0.1"
```

本 crate 整体 re-export `kxed-livewire`，写完整页面只依赖它一个即可；只写自有 HTML 的应用可以只依赖 runtime 层。启用 `kxed` 的 `livewire-sdui` feature 时，同一套类型在 `kxed::plugins::livewire::sdui` 下可用。

`Schema` 保存未 render 的产品节点，`Closure<T>` 是字段、布局和动作共用的求值内核：静态量和 `Fn(&ClosureCtx<'_>) -> T` 是同一种字段值，render 时才求值。`Section`、`Fieldset` 和 `Grid` 通过 `.schema(...)` 组合字段、布局和动作。

```rust,ignore
use kxed_livewire_sdui::{Schema, Section, TextInput};

Section::make("Profile").schema(Schema::new().component(TextInput::make("name").label("Name")))
TextInput::make("domain").label("Domain").prefix("https://").suffix(".com").helper_text("Public hostname").required().live()
TextInput::make("email").label(|ctx| format!("Email ({})", ctx.name())).value(|ctx| default_for(ctx.name()))
```

runtime 层的 `RenderContext` 不认识字段与布局类型。求值产品组件用本 crate 的扩展 trait `SchemaRender`：

```rust,ignore
use kxed_livewire_sdui::{RenderContext, SchemaRender, TextInput};

fn render(context: &RenderContext<'_>) -> kxed_livewire_sdui::Html {
    context.render(TextInput::make("name").label("Name"))
}
```

`ClosureCtx` 在求值时暴露当前字段的 `name()`、字符串 `state()`、`validation_error(field)`、`viewer()` 和 `operation()`；`get(path)` 读取 `LiveComponent::schema_state()` 的直接 key、点分 object path 和数组下标。`RenderOperation` 区分 `Mount`、`Event` 和脱离 runtime 的 `Direct`，因此 visible、required、label、format 与动作参数闭包可以基于跨字段状态、身份和本次 render 阶段求值，而不把业务状态放进 Alpine。

`ElementKind` 是主题槽位而不是字段类型：它是持有默认 class 串与「是否叠加输入基类」标记的 newtype，内置槽位是 `ElementKind::FIELD`、`ElementKind::TEXT_INPUT` 这类关联常量。`ElementKind::new(classes)` 声明容器与装饰槽位；`ElementKind::input_control(classes)` 声明输入控件槽位，`Field::new` 会先写入 `ElementKind::INPUT` 的 kxed-input 再写入槽位自身的 class。取值用 `default_classes()` 与 `has_input_base()`。

自定义字段是普通类型，不需要改本 crate：持有一个名为 `field` 的 `Field`，用上面两个构造函数声明自己的槽位，在 render 里用 `Field::bind` 拿到 `PreparedField`，把 `control_attributes()` 套到控件元素后交给 `wrap(control, chrome, extra_class)`，最后 `impl SchemaComponent` 接入 `Schema`。`kxed_livewire_sdui::schema::field_api` 的 `field_builders!` 一次生成与内置字段一致的链式 builder，`field_class_builders!`、`field_input_attribute_builders!`、`field_live_builders!`、`field_visibility_builders!`、`field_alpine_builders!`、`field_asset_builders!` 与 `component_asset_builders!` 供只需要一组 builder 的组件使用。框架没有字段注册表，扩展点只有 trait、公开类型与这几个宏。

```rust,ignore
use kxed_livewire_sdui::schema::field_api::field_builders;
use kxed_livewire_sdui::{ClosureCtx, ElementKind, Field, FieldChrome, Html, SchemaComponent};

const RATING_STAR: ElementKind = ElementKind::input_control("demo-rating-star");

impl SchemaComponent for Rating {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, selected) = self.field.bind(&self.value, context);
        prepared.wrap(stars(&prepared, &selected), FieldChrome::Group, None)
    }
}

field_builders!(Rating);
```

仓库中的 `examples/livewire-custom-field` 是完整可运行版本。

`Table` 是列表组件。`TableState` 持有查询、上一次成功取回的一页记录与加载状态，`RecordSource` 是取数的唯一入口，`TableColumn` 决定每一列渲染成什么。搜索词、排序、页码、每页条数与筛选全部住在 URL 里：`from_location` 从 path 与 query 重建查询，`handle_event` 返回 `TableEvent::Reload` 时用 `sync_url` 把新查询写回地址，浏览器回退、粘贴链接与换进程重挂因此都落回同一页。

```rust,ignore
use kxed_livewire_sdui::{MemoryRecords, Table, TableEvent, TableQuery, TableState, TextColumn};

let table = TableState::new("users", std::sync::Arc::new(MemoryRecords::new(rows)))
    .with_defaults(TableQuery::new().with_per_page(25));

Table::make(&table)
    .column(TextColumn::make("name").sortable())
    .column(TextColumn::make("team.name").label("Team"))
    .searchable()
    .selectable()
```

每张表以表名为前缀独占 `<表>_search`、`<表>_sort`、`<表>_dir`、`<表>_page`、`<表>_per_page` 与 `<表>_f_<名>` 六组 URL 键，一页放多张表互不干扰；等于 `with_defaults` 的键不写进 URL。行选择是当前页 key 的数组，存在 field store 的 `$table.<表>.selected`，一次能选中的上限因此是 `MAX_PER_PAGE`（100）。`MemoryRecords` 是数据的一份进程本地副本，换进程重挂后查询会从 URL 重建，但原进程内发生过的写入不恢复；N>1 下的 `RecordSource` 必须读全集群可读的存储。列名是记录内的点分路径，第三方列持有一个 `Column` 并实现 `TableColumn` 即可与内置列混排。完整合同见 `docs/LIVEWIRE.md` 第 3.1 节。

`Infolist` 把一条记录写成 `<dl>` 只读详情，`Widgets` 把一组卡片铺成仪表盘栅格。两者不取数、不轮询：记录与数值由调用方在 `mount` 或 `event` 里取好后传进来，`render` 是同步的，刷新走用户动作或 realtime 推送。图表在服务端算好坐标渲染成 inline SVG，浏览器不参与绘制。

```rust,ignore
use kxed_livewire_sdui::{ChartKind, ChartSeries, ChartWidget, Color, Infolist, ListEntry, RepeatableEntry, Stat, StatWidget, TextEntry, Widgets};

Infolist::make(record.clone())
    .entry(TextEntry::make("customer.team.name").label("Team"))
    .entry(TextEntry::make("note").placeholder("no note"))
    .entry(ListEntry::make("tags").limit(3))
    .entry(RepeatableEntry::make("lines").entry(TextEntry::make("sku").inline()))

Widgets::new()
    .widget(StatWidget::make().heading("Summary").column_span(2u8).stat(Stat::make("Revenue", "$ 1380.00").color(Color::Success).chart(trend.to_vec())))
    .widget(ChartWidget::make(ChartKind::Line).labels(["D1", "D2", "D3"]).series(ChartSeries::new("Revenue", trend.to_vec())))
```

entry 的取值路径相对记录本身，缺失路径与 JSON `null` 落到 placeholder，`false` 与 `0` 仍然显示；`TextEntry::limit` 按 char 截断，`RepeatableEntry` 给对象数组的每一项嵌套一个子 `<dl>`。图表支持 `Bar`、`Line`、`Area`、`Doughnut`，没有有限取值时渲染 `empty_message` 而不是空 SVG，写进属性的坐标经 `svg_number` 夹成有限小数。自定义 entry 持有一个 `Entry` 并实现 `InfolistEntry`，自定义 widget 持有一个 `WidgetChrome` 并实现 `Widget`，`entry_builders!` 与 `widget_chrome_builders!` 生成与内置实现一致的链式 builder。完整合同见 `docs/LIVEWIRE.md` 第 3.2 节。

字段值存储、morph、wire protocol、upload 和 browser runtime 属于 `kxed-livewire`。本 crate 不实现 Admin、Resource、ORM CRUD、权限模型或完整设计系统；组件树不直接执行 SQL，业务写操作在 component event handler 中经应用 service 完成。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。

完整合同见仓库中的 `docs/LIVEWIRE.md`。

API 文档：https://docs.rs/kxed-livewire-sdui
