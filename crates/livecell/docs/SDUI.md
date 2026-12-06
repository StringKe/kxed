# SDUI 组件库

`kxed-livecell` 是通用服务端驱动 UI 组件库，提供字段、布局、动作、表格、详情、仪表盘与页面外壳，可脱离 Fly 独立使用。组件基于 [Livecell runtime](LIVECELL.md) 工作，不直接执行 SQL；Resource、权限与租户流程归上层 [Fly](FLY.md)。

依赖配置见 [SDUI README](../README.md)，自定义组件开发见 [扩展指南](LIVECELL-COMPONENT.md)，核心概念定义见 [术语表的 Livecell、SDUI 与 Fly](../../../docs/GLOSSARY.md#livecellsdui-与-fly)。

在 [kxed.dev](https://kxed.dev) 阅读时，带 `demo=` 标记的代码块上方会直接运行同一段源码，各示例状态彼此独立（写法见 [官网示例的 README](../../../examples/site/README.md#实时示例)，示例源码省略 `use kxed_livecell::sdui::*;`）。

## Schema 与求值

SDUI 组件分为 `schema`、`fields`、`layouts` 和 `actions` 四类。`Schema` 保存组件声明树而非预渲染 HTML；所有支持 `Closure<T>` 的配置项同时接受静态值与 `Fn(&ClosureCtx<'_>) -> T` 闭包，统一在渲染期求值。

以下示例用 `Schema` 组合文本、数字、多行文本、滑块、勾选框与开关：

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/inputs
fn inputs(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(
                TextInput::make("inputs_name")
                    .label("姓名")
                    .placeholder("Ada Lovelace")
                    .helper_text("会显示在发票上"),
            )
            .component(NumberInput::make("inputs_seats").label("席位").value("5"))
            .component(Textarea::make("inputs_note").label("备注").rows(3u16))
            .component(Slider::make("inputs_volume").label("音量").value("40"))
            .component(Checkbox::make("inputs_terms").label("接受条款"))
            .component(Toggle::make("inputs_alerts").label("邮件提醒")),
    )
}
```

| 接口 | 作用 |
| --- | --- |
| `Schema::new().component(...)` | 收集顶层组件；`Section`、`Fieldset` 与 `Grid` 通过 `.schema(...)` 嵌套组合 |
| `SchemaRender` | 为 `RenderCtx` 扩展 `ctx.render(component)` 方法，引入 `use kxed_livecell::sdui::SchemaRender` 后可用 |
| `LiveComponent::schema_state()` | 提供当前组件的结构化状态（默认 `Value::Null`），供 `ClosureCtx::get(path)` 按键名、点分路径或数组下标读取 |
| `ClosureCtx` | 渲染期上下文，提供当前字段的 `name()`、`state()`、`validation_error(field)`、`viewer()` 与 `operation()` |
| `RenderOperation` | 区分 `Mount`、`Event` 与脱离 runtime 直接调用 `.render()` 的 `Direct` 阶段 |

利用 `ClosureCtx` 与 `RenderOperation`，字段的显隐、必填、标签、格式化和动作参数均可在服务端基于跨字段状态与身份求值，无需把业务状态放进 Alpine。脱离 `RenderCtx` 时也可直接调用组件的 `.render()` 嵌入 `HtmlXXXX` 树：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::elements::{HtmlButton, HtmlH1, HtmlSection, ToHtml};
use kxed_livecell::Html;
use kxed_livecell::sdui::TextInput;

fn page() -> Html {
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
}
```

`Button` 与 `Action` 使用结构化调用传递参数与元数据，不必将业务参数拼进动作名：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn load_view() -> Button {
    Button::make("Load view")
        .action("loadUserView")
        .arguments([
            serde_json::json!(142),
            serde_json::json!({"tableFilters": {"country": {"values": ["us", "ca"]}}}),
        ])
        .metadata(|ctx: &ClosureCtx<'_>| serde_json::json!({"operation": format!("{:?}", ctx.operation())}))
}
```

需要二次确认或补充表单字段时，在 `Action` 上挂载 `Modal`，弹窗开合留在浏览器端处理，提交时仍走同一个结构化动作调用：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn delete_user() -> Action {
    Action::make("deleteUser")
        .label("Delete")
        .arguments([serde_json::json!(142)])
        .modal(
            Modal::make("Delete user")
                .description("This cannot be undone")
                .schema(Schema::new().component(TextInput::make("reason").live())),
        )
}
```

点击「移除用户」弹出确认框，确认后服务端收到事件并返回通知：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/modal
#[derive(Default)]
struct Removal {
    removed: u32,
}

impl LiveComponent for Removal {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "remove_user" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.removed += 1;
        ctx.notify("success", format!("已移除用户（累计 {} 次）", self.removed));
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(
            Action::make("remove_user")
                .label("移除用户")
                .color(Color::Danger)
                .modal(Modal::make("移除用户").description("此操作无法撤销。")),
        )
    }
}
```

Modal 与结构化动作的运行规则：

- 缺省标题：`requires_confirmation()` 纯确认框默认取「执行这个操作？」（文案键 `sdui-modal-heading`）；带 `schema`（`modal_schema` 或 `Modal::schema`）的表单弹窗默认取触发按钮文字；显式指定 `modal_heading` 或 `Modal::make` 标题时以指定值为准。
- 字段隔离：Modal 内的表单字段写入 `$modal:<action key>` 命名空间，同名字段互不串值，服务端通过 `modal_field(key, field)` 读取。
- 无障碍与焦点：面板带 `role="dialog"`、`aria-modal`、`aria-labelledby`、可选 `aria-describedby`、右上角关闭按钮与首尾焦点陷阱；按 Escape、点取消、关闭或遮罩后焦点归还触发按钮。
- 关闭时机：开合由 runtime 的 `kxedDisclosure` 管理，仅当收到目标匹配的 `message.completed` 钩子（同时派发 `kxed:message.completed` 窗口事件）且校验通过时才关闭弹窗，报错或校验失败时保持打开。第三方也可通过钩子、指令与 `HtmlXXXX` 自行实现浮层。
- 参数输入：`arguments(...)` 接受数组、`Vec<Value>` 或 `|ctx: &ClosureCtx| Vec<Value>` 闭包；`metadata(...)` 接受 `Value` 或闭包（仅非空 JSON 对象时输出）。
- 参数读取：按钮输出转义后的 `data-livecell-params` 与 `data-livecell-metadata`，服务端以 `ComponentOperation::Call { params, metadata }` 读取，并须将事件参数视为不可信输入校验。

`Button`、`Link`、`Action` 与 `ActionGroup` 共用 `ActionChrome` 管理外观与权限：

- 外观与权限：支持 `label`/`hidden_label`、`visible`、`authorize`（为假时不渲染）、`icon`/`icon_position`、`tooltip`、`badge`/`badge_color`、`keybindings`、`color`、`size(Size)`（写 `data-kxed-size`，见[尺寸体系](#尺寸体系)）、`variant`、`disabled`、附加属性与静态资产。
- Alpine 约束：`.alpine(directive, expression)` 与 `extra_attribute` 中的表达式仅限使用 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)。
- 快捷键与徽标：`keybindings` 输出触发按钮上的 `data-livecell-shortcut`（JSON 数组，由 `ActionChrome::shortcut_bindings()` 生成），`.kxed-action` 外壳仅在含 Modal 或快捷键提示时渲染；纯图标按钮（`hidden_label` 加 `icon`）呈正方形，徽标改为右上角 `badge_color` 实心角标。
- 禁用链接：禁用态 `Link`（`disabled()`、`disabled_if(..)`）或未过 scheme 白名单的 URL 不写 `href` 与 `data-livecell-navigate`，改写 `aria-disabled="true"`、`tabindex="-1"` 与 `data-kxed-disabled`（忙碌态仅写 `aria-disabled`，不触发禁用样式）。
- 动作分组：`ActionGroup` 默认将动作收入 [Menu](#menu)，`inline()` 改为并排平铺，`overflow(n)` 平铺前 `n` 个可见项并将其余收入「更多」菜单。

常用业务动作预置了标签、颜色与确认文案（不含持久化逻辑），每个操作区只保留一个主色实心按钮（显式调 `primary()` 或 `color(Color::Primary)`，中性按钮用默认的 `Color::Default`，不用 `Color::Gray`）：

| 构造函数 | 按钮外观 |
| --- | --- |
| `EditAction`、`ViewAction`、`ReplicateAction` | 中性的 `Color::Default` 描边按钮 |
| `DeleteAction` | 触发按钮是 `Color::Danger` 描边按钮，确认框里的提交按钮才是 danger 实心按钮 |
| `CreateAction` | 主色实心 |

四种常用按钮外观：

<!-- 不编译：摘自 examples/site/src/demos/sdui_actions.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/buttons
fn buttons(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        FusedGroup::make().schema(
            Schema::new()
                .component(Button::make("保存").primary())
                .component(Button::make("预览").outlined())
                .component(Button::make("归档").ghost())
                .component(Button::make("删除").color(Color::Danger).outlined()),
        ),
    )
}
```

组件在 `event` 中按 `ComponentEvent` 的 `target` 字段处理 `Action` 点击，并通过 `Notification` 发送反馈：

<!-- 不编译：摘自 examples/site/src/demos/sdui_actions.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/notify
#[derive(Default)]
struct Notify {
    sent: u32,
}

impl LiveComponent for Notify {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "notify_save" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.sent += 1;
        Notification::success("草稿已保存")
            .body(format!("本页已保存 {} 次。", self.sent))
            .duration(Duration::from_millis(2_500))
            .send(ctx);
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(Action::make("notify_save").label("保存草稿").primary())
    }
}
```

底层 `HtmlXXXX` 仅封装 HTML 标签、属性与子节点，手写标记继续使用 `html!`；字段外壳、语义 class 与 Livecell 数据绑定由 `TextInput`、`Select`、`Button` 等 SDUI 组件提供。

**编写自定义字段**无需向全局注册表登记，按以下步骤组合 `ElementKind` 与 `Field` 即可接入 `Schema`、`Section`、`Grid`、`Tabs`、`Repeater`、`Validator::from_schema` 与 `Dehydrator::from_schema`：

1. 声明槽位：容器用 `ElementKind::new(classes)`，输入控件用 `ElementKind::input_control(classes)`（叠加 `ElementKind::INPUT` 基类，与 `FIELD`、`TEXT_INPUT` 一致，可用 `default_classes()`、`has_input_base()` 查询）。
2. 绑定状态：结构体持有 `field: Field`（`Field::new(name, kind)`），渲染时调 `Field::bind`、`bind_bool`、`bind_values` 或 `prepare` 取得 `PreparedField`。
3. 挂载属性：文本控件挂 `control_attributes()`，选择类挂 `choice_control_attributes(ChoiceControlKind)`（见[交互状态](#交互状态)），再调 `PreparedField::wrap(control, chrome, extra_class)` 补齐外壳。
4. 校验与排版：`kxed_livecell::sdui::schema::field_api::field_builders!(MyField)` 生成 `rule`/`rules`/`validation_attribute`/`validation_message`/`mark_as_required`。
5. 钩子与布局：同宏还含 `format_state_using`/`after_state_hydrated`/`dehydrate_state_using`/`saved`/`trim`/`strip_characters`/`transform`（见[校验与提交面](#校验与提交面)）及 `autofocus`/`hidden`/`tooltip`/`column_span[_sm|_md|_lg]`/`copyable`。
6. 细分宏：`field_class_builders!`、`field_input_attribute_builders!`、`field_live_builders!`、`field_visibility_builders!`、`field_alpine_builders!`、`field_asset_builders!` 与 `component_asset_builders!(assets)`。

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

完整可运行示例见 `examples/livecell-custom-field`，该 crate 仅依赖 facade 的 `livecell-sdui` 特性，声明 `demo-rating` 与 `demo-rating-star` 槽位及独立 CSS，与内置 `TextInput` 同处一个 `Section`。

## 字段事件

字段通过 `LiveBinding` 控制向服务端同步值的时机，通过 `on(DomEvent, EventAction)` 绑定键盘或焦点等业务动作：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use std::time::Duration;

fn default_for(name: &str) -> String { format!("{name}@example.com") }

fn fields() {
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
}
```

以下示例中，`live()` 字段在输入防抖后将最新值同步给服务端组件：

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/live-field
#[derive(Default)]
struct LiveField {
    typed: String,
}

impl LiveComponent for LiveField {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:live_query" => {
                self.typed = event.payload["value"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned()
            }
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(
                TextInput::make("live_query")
                    .label("搜索")
                    .placeholder("在这里输入")
                    .live(),
            ),
            HtmlP::new()
                .child(Html::text(&format!("服务端收到：{}", self.typed)))
                .to_html(),
        ])
    }
}
```

| 配置方法 | 触发与发送行为 |
| --- | --- |
| 未调用 `live`（默认） | 输入留在浏览器，随下一次动作批次一并提交（见 [非 live 字段随表单提交](LIVECELL.md#6-render-和-morph)）；纯客户端联动用 `$get` / `$set` |
| `.live()` | 监听 `input` 事件，默认带 150 ms 防抖 |
| `.live_with(LiveBinding)` | 自由组合 `input`、`on_change()`、`on_focus()`、`on_blur()` 与 `on_enter()`；不含 `input` 时默认立即发送 |
| `.debounce(Duration)` / `.throttle(Duration)` | 写入 `data-livecell-debounce` 或 `data-livecell-throttle`（整数毫秒）；两者互斥，后设置者生效 |
| `.on(DomEvent, EventAction)` | 绑定原生事件动作，支持与字段更新合并发送（见 [Livecell 的 Render 和 morph](LIVECELL.md#6-render-和-morph)），服务端仍须校验参数与权限 |

节流与输入法细节：

- 节流策略：`throttle(interval)` 首次触发立即发送，间隔期内保留最后一次输入并在到期时发送，持续打字不会无限推迟更新。
- 输入法与冒泡保护：中文等输入法组合输入期间不发送中间 `input`，按下候选确认的 Enter 也不触发提交，组合结束后再发送最终文本；事件只读取绑定控件自身，忽略子控件冒泡的输入。
- 时长参数统一：字段事件、表格搜索、可编辑列、全局搜索、Tooltip/HoverCard 延时及通知存活时间一律使用 `std::time::Duration`。所有组件均支持链式配置、`Closure<T>` 动态求值与自定义组件扩展。

## 表格

`Table` 将分页记录渲染为具备排序、搜索、筛选、行选择与行内编辑能力的 `<table>`。它由三部分协作：`TableState` 持有查询条件与当前页数据，`RecordSource` 在 `mount` 与 `event` 中异步取数，`TableColumn` 在同步的 `render` 中把记录渲染为单元格。

以下示例演示列排序、按姓名搜索、分页与勾选后的底部批量操作条：

<!-- 不编译：摘自 examples/site/src/demos/sdui_data.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/table
struct Members {
    table: TableState,
    archived: usize,
}

impl Members {
    fn new() -> Self {
        let rows = [
            ("Ada Lovelace", "管理员", 12),
            ("Grace Hopper", "编辑", 8),
            ("Alan Turing", "访客", 3),
            ("Edsger Dijkstra", "编辑", 5),
            ("Barbara Liskov", "管理员", 9),
            ("Donald Knuth", "访客", 2),
        ];
        let source = record_loader(move |query: TableQuery| async move {
            let records = rows
                .iter()
                .enumerate()
                .map(|(id, (name, role, seats))| json!({"id": id, "name": name, "role": role, "seats": seats}));
            MemoryRecords::new(records.collect::<Vec<Value>>())
                .searchable(["name"])
                .load(&query)
                .await
        });
        let table =
            TableState::new("members", source).with_defaults(TableQuery::new().with_per_page(4));
        let capabilities = Self::view(&table).capabilities();
        Self {
            table: table.declare(capabilities),
            archived: 0,
        }
    }

    fn view(state: &TableState) -> Table {
        Table::make(state)
            .caption("成员")
            .column(
                TextColumn::make("name")
                    .label("姓名")
                    .sortable()
                    .searchable(),
            )
            .column(TextColumn::make("role").label("角色").badge().sortable())
            .column(NumberColumn::make("seats").label("席位").sortable())
            .searchable()
            .search_placeholder("搜索姓名")
            .selectable()
            .bulk_actions(
                Schema::new().component(
                    Action::make("archive_selected")
                        .label("归档")
                        .color(Color::Danger),
                ),
            )
    }
}

impl LiveComponent for Members {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "archive_selected" {
            self.archived += 1;
            ctx.notify(
                "success",
                format!("已请求归档（累计 {} 次）", self.archived),
            );
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(Self::view(&self.table))
    }
}
```

**生命周期与查询能力白名单**：组件在 `mount` 中从 URL 恢复查询并加载首页，在 `event` 中处理交互并同步 URL：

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

构造 `TableState` 时，须在 `read_location` 之前通过 `Table::capabilities()` 提取表格开放的查询维度并传给 `TableState::declare`：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use std::sync::Arc;

fn users_table(state: &TableState) -> Table {
    Table::make(state)
        .column(TextColumn::make("name").sortable().searchable())
        .filter(SelectFilter::make("role"))
        .searchable()
}

fn users_state(source: SharedRecordSource) -> TableState {
    let table = TableState::new("users", source);
    let capabilities = users_table(&table).capabilities();
    let table = table.declare(capabilities);
    table
}
```

- 能力收集：`TableCapabilities` 汇总 `sortable` 排序列、`searchable` 单列搜索、`TableFilter`、`group` 分组列及工具条 `searchable()`（默认排序/分组列可翻转方向；自定义筛选用 `TableCapabilities::filters` 补充后 `merge`）。
- 白名单过滤：未调 `declare` 时仅开放翻页、条数与列显隐；未声明的 URL 参数在 `TableUrl::decode` 中跳过，同类事件返回 `Unchanged`，`TableQuery::capabilities()` 随查询传给数据源（纯服务端构造为 `None`）。
- 事件三态：`apply_event` 返回 `Ignored`、`Unchanged` 或 `Reload`；`handle_event` 在 `Reload` 时自动取数，`handle` 额外将整页全选写回 store。
- URL 同步：`sync_url` 调用 `EventCtx::navigate` 重新挂载并释放旧页；列显隐、列顺序与密度变化返回 `Unchanged`，可在 `!TableState::matches_location()` 时调 `sync_url` 写入地址。
- 参数钳制与退页：搜索词截断至 `MAX_SEARCH_CHARS`（256 字符），每页条数限制在 `1..=MAX_PER_PAGE`（100）；页码模式越界时 `TableState::load` 自动退回末页（总数为 0 退第 1 页，同 `PaginationState::set_total`）重查。

**数据源与分页模式**：`RecordSource` 只需实现异步 `load(&self, query: &TableQuery)`，SQL、HTTP、缓存或内存集合均可接入：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use serde_json::Value;

struct UserRepository;

impl UserRepository {
    async fn page(&self, _offset: u64, _limit: u32, _search: &str, _sort: Option<&TableSort>) -> Result<(Vec<Value>, u64), String> {
        Ok((Vec::new(), 0))
    }
}

struct Users { repository: UserRepository }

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

- 数据源包装：`TableState::new` 与 `ListState::new` 接受 `RecordSource`、`SharedRecordSource::new(source)` 或 `record_loader(...)` 异步闭包；`Record::keyed` 提取行主键写入 `data-livecell-key`（缺失回退行序号）供 morph 复用。
- 内存数据源：`MemoryRecords` 为进程内副本（支持 `MemoryRecords::searchable`），多实例部署须改用共享存储数据源。
- 页码分页（默认）：`RecordPage::with_total` 渲染完整页码条（文案键 `sdui-pagination-total`，条数下拉取 `per_page_options` 或 `per_page_options_or`，超 7 页由 `page_items` 折叠为 `kxed-pagination-ellipsis`）；仅调 `with_more` 时只显示上下页。
- 游标分页：`TableQuery::new().cursor_pagination()` 开启，数据源读 `query.cursor()` 并以 `RecordPage::with_cursors(previous, next)` 返回前后游标（提供 `previous_url`/`next_url`，要求唯一标量行键）。查询条件变更会清空游标，内置游标上限 16 KiB 且不含权限签名，每次加载仍须校验权限。

**错误分级与表体状态**：表体根据加载结果渲染带 `data-state` 的状态行，刷新已有数据时不清空旧行，而是在滚动区叠加延迟 `--kxed-delay-busy` 淡入的半透明加载遮罩（由触发控件的 `data-kxed-busy="true"` 或外层的 `aria-busy="true"` 驱动）：

| 表体 `data-state` | 触发条件与界面表现 |
| --- | --- |
| `loading` | 首次取数尚未返回时渲染 `skeleton_rows` 行骨架，首行带 `loading_label` 读屏提示 |
| `empty` | 取数成功但记录为空时渲染空态与引导动作 |
| `error` | 可重试失败保留旧行并渲染带重试键（发 `TableState::reload_action()` 即 `$table.<表>.$reload`）的 `role="alert"` 行；`RecordError::permanent` 清空记录与选中项且无重试键 |
| `forbidden` | `RecordError::forbidden`（永久错误子类）仅渲染 `forbidden_heading`、错误说明与 `forbidden_actions(..)`，不混入空态动作 |

- 错误多语言：`RecordError` 用 `with_builtin_message(builtin.message(key))` 或 `RecordError::translated(...)` 绑定目录（渲染调 `localized_message(ctx)`，日志读 `message()`，与 `ResourceError` 互转，见[界面语言](#界面语言)）。
- 内置错误与日志：SDUI 取数错误带 `sdui-record-error-` 前缀；主键缺失/重复或分页模式不匹配时提示联系管理员，并在 `kxed::livecell` warn 日志记录 `reason`（`missing_key`、`duplicate_key`、`pagination_mode_mismatch`）。

**URL 查询键与内部状态路径**：每张表以表名为前缀独占一组 URL 参数（等于 `with_defaults` 默认值时省略，游标首页保留 `<表>_cursor=`，筛选值按默认值 JSON 类型回解，解析失败则清除该维）：

| 键 | 含义 |
| --- | --- |
| `<表>_search` | 全局搜索词 |
| `<表>_sort` | 排序列名，空串表示不排序 |
| `<表>_dir` | 排序方向 `asc`（缺省）或 `desc` |
| `<表>_page` | 1-based 页码（`TableQuery::offset()` 返回 0-based 偏移），仅页码模式有效 |
| `<表>_cursor` | 不透明游标，空串表示首页，仅游标模式有效 |
| `<表>_per_page` | 每页条数，限制在 `1..=MAX_PER_PAGE` |
| `<表>_f_<名>` | 单维筛选值，空串表示清除 |
| `<表>_s_<列>` | 单列搜索词 |
| `<表>_group` / `<表>_group_dir` | 分组列名与方向（`asc` 或 `desc`） |
| `<表>_cols` / `<表>_order` | 逗号分隔的可见列名与用户自定义列顺序（未列出的已声明列按原序排在末尾） |
| `<表>_density` | 行密度：`large`、`middle`（缺省）或 `small` |

- Store 查询路径：控件写 `field:$table.<表>.<键>`（含 `search`、`sort`、`dir`、`page`、`cursor`、`per_page`、`f_<名>`、`s_<列>`、`group`、`group_dir`；纯数字表名补前缀如 `$table._2024`）。
- Store 视图路径：同命名域还保存 `cols`、`order`、`density`、`selected`、`expanded`、`details`、`draft_<名>` 与 `filters_open`；全选、展开、列移动按钮经 `data-livecell-update` 与 `data-livecell-update-value` 发送。
- 拖拽重排：容器写 `data-livecell-reorder="$table.<表>.$reorder"`，行带 `draggable="true"`、`data-livecell-reorder-index`/`key`，落定后由 `TableState::reorder` 返回 `Option<TableReorder>`。
- 行选择与失效：`selectable()` 开启勾选与整页全选（发 `{"$page": true}` 写回 `$table.<表>.selected`，上限 `MAX_PER_PAGE`）；查询变化默认置位 `selection_stale` 清空选中（`keep_selection_on_reload` 保留）。
- 批量与行动作求值：服务端应从 `TableState::selection(ctx.field_store())` 读取选中主键；`bulk_actions` 求值根为 `{"selected": [...], "count": n, "available": m}`，`row_actions` 求值根为单行记录。
- 行内编辑：可编辑列绑定至转义后的 `$table.<表>.$edit.<列>:<行 key>`，在 `event` 中调用 `Table::edit(ctx, event)` 解析并复核，返回 `Option<TableEdit { column, key, value }>`（业务层仍须按 `Viewer` 校验权限）：

| 复核对象 | 服务端放行条件 |
| --- | --- |
| 列 | 已声明可编辑（`TableColumn::accepts_edit`）且表级 `visible` 为真（用户列显隐偏好不影响复核） |
| 行 | 位于当前页，且该行 `disabled` 求值为假 |
| 下拉 / 布尔值 | 下拉值须在候选选项内；开关与勾选框须为布尔值 |

**筛选器与筛选布局**：内置四种 `TableFilter` 实现，并通过 `filters_layout(FiltersLayout)` 切换排布方式：

- 预设筛选器：`SelectFilter`（原生单选或 `multiple()` 勾选下拉）、`TernaryFilter`（是/否/全部）、`DateRangeFilter`（展开 `<键>_from`/`_to` 两个月历 `DatePicker`，占位键 `sdui-date-from-placeholder`/`sdui-date-to-placeholder`）。
- 自定义筛选器：`CustomFilter::make` 接收用 `TableState::filter_path` 命名的即时生效 Schema；`CustomFilter::bound(label, keys, build)` 按 `PreparedFilter::field_name(key)` 适配草稿并用 `PreparedFilter::value`/`text` 赋初值。

| `FiltersLayout` | 展示位置与窄屏响应 | 生效方式 |
| --- | --- | --- |
| `Panel`（缺省） | 工具条折叠面板，已生效项额外展示指示条与清除链接 | 控件改动立即生效 |
| `Query` | 上方 `role="search"` 栅格表单（`visible_filter_count` 缺省 `DEFAULT_VISIBLE_FILTERS` = 3，写 `filters_open`）；40rem 以下收为抽屉 `$drawer.<表>-filters` | 草稿写 `draft_<键>`，点「查询」或「重置」发 `$table.<表>.$filters` |
| `Light` | 工具条内一行摘要标签（取 `TableFilter::summary`），点击展开 `kxedDisclosure` 浮层 | 草稿写 `draft_<键>`，浮层内点「应用」生效 |

脱离表格单独筛选 `List` 等组件时，使用同名的 `FilterState` 搭配 `QueryFilter` 或 `LightFilter` 共享 URL 查询键（文案可通过 `filter_texts(FilterTexts)` 替换）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;
use std::sync::Arc;

fn status_filter() -> SelectFilter { SelectFilter::make("status") }

fn feed(source: SharedRecordSource) {
    let filters = FilterState::new("feed");
    let capabilities = QueryFilter::make(&filters).filter(status_filter()).capabilities();
    let filters = filters.declare(capabilities.clone());
    let list = ListState::new("feed", source).declare(capabilities);

    // render 里，`filters` 是组件持有的同一份 FilterState：
    QueryFilter::make(&filters).filter(status_filter()).visible_filter_count(2);
    let _ = list;
}
```

**工具条、列配置、树形表与展开行**：

- 区域顺序与吸顶：自上而下依次为查询表单、工具条（起始侧 `kxed-table-toolbar-search` 放搜索与筛选，末尾侧 `kxed-table-toolbar-options` 放 `toolbar` 动作、分组、密度与列设置）、生效筛选条、批量操作条、表格（带键盘可聚焦横向滚动区，由 `caption` 提供可访问名）与分页条。Panel 内无自带纵向滚动的表格在 48rem 以上自动将表头吸顶于顶栏下方。
- 汇总与分组：数据源通过 `RecordPage::with_summaries` 提供整表汇总、通过 `RecordGroup` 提供分组头与组汇总；列通过 `summarize()`、`summarize_with(...)` 与 `summary_label(...)` 声明汇总渲染。
- 列显隐与密度：`toggleable()`/`toggleable_hidden()` 写 `<表>_cols`（`Table::visible_column_names` 读取）；`reorderable_columns()` 写 `order`；`density(TableDensity)` 与 `with_density_select()` 管行高（见[尺寸体系](#尺寸体系)）。
- 宽度与窄屏：`width`、`min_width`、`align` 控制列宽与对齐；`hidden_on_narrow()`（`kxed-col-narrow-hidden`）在 40rem 以下隐藏该列，`Table::stacked_on_narrow()` 则在 40rem 以下将每行转为堆叠卡片。
- 行链接与导航骨架：`record_url` 设置整行跳转链接，配合 `record_skeleton(RouteSkeleton)` 或按行求值的 `record_skeleton_by(|ctx| ..)` 声明目标页骨架；单列链接用 `url(..)` 与 `skeleton(RouteSkeleton)`。
- 固定列与滚动：`fixed_start()`、`fixed_end()` 固定首尾数值宽度列，`fixed_actions(width)` 固定操作列（关键字宽度由 runtime 测量 `data-kxed-table-actions` 写入 `--kxed-table-actions-width`）；`scroll_x(min_width)` 与 `max_height(height)` 控制横纵滚动，大数据集走服务端分页。
- 树形行：记录带 `Record::with_children`/`with_lazy_children`（`tree_records` 组装），查询调 `TableQuery::with_tree`；首列按 `tree_indent` 缩进，写 `$table.<表>.expanded` 调 `RecordSource::children`（深度上限 `MAX_DEPTH` = 32）。
- 树形勾选：`aria-checked="mixed"` 与 `data-livecell-indeterminate` 表达半选，`TableState::check_strictly()` 关联动，`check_state` 返回 `RowCheckState`。
- 展开行：`expandable(|row| ...)` 接收 `ExpandedRow { ctx, record, detail }`，经 `$table.<表>.details` 调 `RecordSource::detail` 预取详情。
- 数值与日期列：点分列名支持 `sortable_by`；`NumberColumn` 含 `format_number`、`currency`/`prefix`/`suffix`、`viewer_locale()`；`DateColumn` 与详情 `DateEntry` 区分瞬时时刻（ISO/Unix `TimestampUnit`/`.unix_secs()`/`.unix_ms()`、`viewer_time_zone()`、`relative()`、hover `title`）与纯日历日（`.calendar_date()`，严禁 `data-livecell-tz`）；`DatePicker`/`DateTimePicker` 支持 `.viewer_time_zone()`/`.time_zone(...)` 双向换算；`DateRangeFilter` 支持按 `ViewerTimezone`/IANA 时区换算 UTC 半开区间。
- 安全与扩展：编号列用 `nowrap()`/`wrap()`，行操作用 `ActionGroup::overflow(2)`；仅 `TextColumn::html` 直出 HTML，链接走 `is_safe_href`。
- 自定义列：实现 `TableColumn` 并调 `column_builders!`、`column_link_builders!`、`column_edit_builders!`（见 `examples/livecell-foundation` `/users`）。

## 批量操作条

`ActionBar` 在存在已选记录时展示已选计数、「全选」、「清除选择」与批量操作按钮；选中集合为空时不输出任何 DOM。

勾选表格任意行即可在底部看到 `ActionBar`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_data.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/table
struct Members {
    table: TableState,
    archived: usize,
}

impl Members {
    fn new() -> Self {
        let rows = [
            ("Ada Lovelace", "管理员", 12),
            ("Grace Hopper", "编辑", 8),
            ("Alan Turing", "访客", 3),
            ("Edsger Dijkstra", "编辑", 5),
            ("Barbara Liskov", "管理员", 9),
            ("Donald Knuth", "访客", 2),
        ];
        let source = record_loader(move |query: TableQuery| async move {
            let records = rows
                .iter()
                .enumerate()
                .map(|(id, (name, role, seats))| json!({"id": id, "name": name, "role": role, "seats": seats}));
            MemoryRecords::new(records.collect::<Vec<Value>>())
                .searchable(["name"])
                .load(&query)
                .await
        });
        let table =
            TableState::new("members", source).with_defaults(TableQuery::new().with_per_page(4));
        let capabilities = Self::view(&table).capabilities();
        Self {
            table: table.declare(capabilities),
            archived: 0,
        }
    }

    fn view(state: &TableState) -> Table {
        Table::make(state)
            .caption("成员")
            .column(
                TextColumn::make("name")
                    .label("姓名")
                    .sortable()
                    .searchable(),
            )
            .column(TextColumn::make("role").label("角色").badge().sortable())
            .column(NumberColumn::make("seats").label("席位").sortable())
            .searchable()
            .search_placeholder("搜索姓名")
            .selectable()
            .bulk_actions(
                Schema::new().component(
                    Action::make("archive_selected")
                        .label("归档")
                        .color(Color::Danger),
                ),
            )
    }
}

impl LiveComponent for Members {
    async fn mount(&mut self, _ctx: &mut MountCtx<'_>) -> LiveResult {
        self.table.load().await;
        Ok(())
    }

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target == "archive_selected" {
            self.archived += 1;
            ctx.notify(
                "success",
                format!("已请求归档（累计 {} 次）", self.archived),
            );
            return Ok(());
        }
        match self.table.handle(&event, ctx).await {
            TableEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(Self::view(&self.table))
    }
}
```

| 方法 | 说明 |
| --- | --- |
| `ActionBar::make(target, selected)` | 绑定选中数组所在的 `field:` 目标路径与当前有效主键列表 |
| `.select_all(value, available)` | 声明全选写入值与当前页可选总数（限当前已加载记录，已选满时自动隐藏按钮） |
| `.actions(schema)` | 挂载 `Action`、`Button` 或 `ActionGroup`；求值根为 `{"selected": [...], "count": n, "available": m}` |
| `.position(ActionBarPosition)` / `.sticky()` | `Top`（独立使用时的缺省）内联在数据区上方；`Bottom` 或 `sticky()` 吸底浮动，随数据区滚出视口离开 |
| `.texts(ActionBarTexts)` | 替换 `label`（缺省 `Bulk actions`）、`selected`、`clear` 与 `select_all` 文案 |

交互与宿主集成细则：

- 无障碍与样式：外壳为 `role="toolbar"`，计数位于 `aria-live="polite"` 区域；样式见 `action-bar.css`（槽位 `kxed-action-bar`、`-count`、`-actions`、`-top`、`-bottom`），全选与清除经 `$kxed.request.update` 发送。
- `Table` 集成：默认取 `ActionBarPosition::Bottom` 避免勾选时挤压表体，全选发送 `{"$page": true}`（上限 100），通过 `selected_count_label`、`action_bar_label`、`action_bar_position`、`select_all_label` 与 `clear_selection_label` 定制。
- `List` 集成：未选中时显示等高的「全选」工具条；默认取 `Top`（选中后原位替换为 `ActionBar`，设为 `Bottom` 时保留顶部条并在列表末尾浮动），通过 `ListTexts::selected_count`（缺省 `sdui-action-bar-selected`「已选 { $count } 项」）、`List::action_bar_position` 与 `action_bar_label` 定制。

## 只读详情与仪表盘

`Infolist` 将单条记录渲染为 `<dl>` 只读详情列表，`Widgets` 将统计卡与图表排布为响应式仪表盘栅格；两者均为同步渲染的 `SchemaComponent`，数据由调用方在 `mount` 或 `event` 中预先加载。

单条记录渲染为带嵌套路径、空值占位、复制按钮、数组截断与货币格式的 `Infolist`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_detail.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/infolist
fn infolist(ctx: RenderCtx<'_>) -> Html {
    let record = json!({
        "id": "ORD-4821",
        "customer": {"name": "Ada Lovelace", "email": "ada@example.com"},
        "note": null,
        "tags": ["加急", "礼品", "易碎", "补货"],
        "total": 1380
    });
    ctx.render(
        Infolist::make(record)
            .entry(TextEntry::make("id").label("订单").copyable())
            .entry(TextEntry::make("customer.name").label("客户"))
            .entry(TextEntry::make("customer.email").label("邮箱").copyable())
            .entry(TextEntry::make("note").label("备注").placeholder("无备注"))
            .entry(ListEntry::make("tags").label("标签").limit(3))
            .entry(NumberEntry::make("total").label("合计").currency("¥")),
    )
}
```

服务端直接生成内联 SVG 统计卡与图表，无需浏览器端图表库：

<!-- 不编译：摘自 examples/site/src/demos/sdui_detail.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/dashboard
fn dashboard(ctx: RenderCtx<'_>) -> Html {
    let days = ["周一", "周二", "周三", "周四", "周五"].map(String::from);
    let revenue = vec![820.0, 940.0, 610.0, 1180.0, 1330.0];
    ctx.render(
        Widgets::make()
            .widget(
                StatWidget::make()
                    .heading("本周")
                    .stat(
                        Stat::number("收入", revenue.iter().sum::<f64>())
                            .currency("¥")
                            .color(Color::Success)
                            .chart(revenue.clone()),
                    )
                    .stat(Stat::number("订单", 64).color(Color::Primary)),
            )
            .widget(
                ChartWidget::make(ChartKind::Bar)
                    .heading("每日收入")
                    .labels(days.clone())
                    .series(ChartSeries::new("收入", revenue.clone()).color(Color::Primary)),
            )
            .widget(
                ChartWidget::make(ChartKind::Line)
                    .heading("趋势")
                    .labels(days)
                    .series(ChartSeries::new("收入", revenue).color(Color::Primary)),
            ),
    )
}
```

表单与详情、列表共用 Schema 派生辅助方法：

| 方法 | 说明 |
| --- | --- |
| `Infolist::from_schema(record, form)` | 将表单顶层非敏感、当前可见字段自动转为同名同标签的 `TextEntry` |
| `Table::from_schema(state, form)` | 将表单顶层非敏感字段自动转为同名同标签的 `TextColumn` |
| `Schema::field_names()` | 按声明顺序返回全部顶层非敏感字段名（含隐藏页签/步骤，不含 `Repeater`/`Builder` 子字段） |
| `Schema::field_label(name, page)` | 按页面语言返回字段标签（未声明时如 `unit_price` 推导为 `Unit price`，未知字段返 `None`） |
| `Schema::project(record)` | 从完整记录中仅提取表单声明的顶层与点分嵌套字段，用于收敛详情与编辑初值 |

两类组件遵循三条共同规则：不自行取数（`render` 同步消费外部传入数据）；不主动轮询（仅 `Stat::countdown` 由 `kxedCountdown` 每秒刷新剩余时间并在到期时可选触发一次动作）；图表坐标在服务端由 `Bounds` 与 `Plot` 算好输出为内联 SVG，支持 morph 直接替换。

**Infolist 与内置 Entry**：`Infolist::make` 接受 `Value` 或闭包并将记录设为求值根，点分路径如 `customer.team.name` 自动下钻（缺失或 `null` 显示 `placeholder`，`false` 与 `0` 正常展示）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Infolist, ListEntry, NumberEntry, RepeatableEntry, TextEntry};

fn order(record: &serde_json::Value) -> Infolist {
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
}
```

| Entry / 布局组件 | 用途与关键配置 |
| --- | --- |
| `TextEntry` | 文本展示；`limit` 按字符截断，`markdown()` 复用编辑器安全排版，`html()` 经 `sanitize_html` 白名单输出（不与 `limit`/`prefix`/`suffix` 混用） |
| `NumberEntry` | 与 `NumberColumn` 共用 `precision`、`group_separator`、`decimal_separator` 及支持闭包的 `prefix`、`suffix`、`currency("¥")` |
| `BooleanEntry` / `IconEntry` | 布尔状态与图标；`IconEntry` 可用 `label_for(value, text)` 或 `boolean_labels(truthy, falsy)` 补齐可见文字与读屏名 |
| `ColorEntry` / `ImageEntry` / `UrlEntry` | 颜色走 `css_color` 白名单，图片与链接走 `is_safe_href` 白名单，不合法值回退为纯文本或占位 |
| `ListEntry` / `KeyValuesEntry` | 数组渲染为 badge 组（超 `limit` 折叠为 `+N`）；对象渲染为键值表 |
| `RepeatableEntry` | 对象数组默认嵌套子 `<dl>`；`table()` 切换为紧凑明细表，40rem 以下每行自动堆叠为卡片 |
| `CodeEntry` / `JsonEntry` | 横向滚动的 `<pre><code>` 代码块与只读 JSON 折叠树 |
| `Split` | 按权重将 entry 或任意 `SchemaComponent` 横排（48rem 起分列，`no_wrap` 强制单行） |

- 通用装饰：`Entry` 含 `tooltip`、`url`/`open_in_new_tab`、`align`、`hidden_label`、`default`、`placeholder`、`column_span*`、`copyable`、`text_size(Size)`、`weight`、`color`、`icon`、`badge`（`ToggleColumn` 用 `sdui-toggle-on`/`off`）。
- 自定义 Entry：结构体持有 `Entry::new(name, kind)` 并实现 `InfolistEntry`，调用 `entry_builders!` 或 `entry_common_builders!` 生成链式方法（`NumberInput` 设 `step("0.01")` 补零两位）。
- 描述外观：`surface(Surface)` 见[容器外观](#容器外观)；支持 `horizontal()`（`DescriptionsLayout::Horizontal`）、`label_width`、`size`、`density(TableDensity)` 与 `columns*`（写 `--kxed-cols*`、`--kxed-infolist-label-width`）。

**Widgets、StatWidget 与 ChartWidget**：`Widgets` 按容器查询（`100cqi`）自适应列数，子卡片通过 `column_span`（写入 `--kxed-widget-span`）声明跨列并在窄屏自动收为单列：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{ChartKind, ChartSeries, ChartWidget, Color, Stat, StatWidget, Widgets};

fn summary(trend: &[f64]) -> Widgets {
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
}
```

- 卡片外壳与扩展：`WidgetChrome` 管理 `h2` 标题、说明、`extra`、`footer`、跨度与可见性；自定义部件实现 `Widget` 并调 `widget_chrome_builders!`，入口链接组放入 `kxed-widget-links`。
- `StatWidget` 与迷你图：`Stat` 排布标签、`--kxed-font-size-xl` 主数值与 `kxed-stat-foot`（迷你图 `chart`/`area`/`bars`/`meter(percent)` 加 `footer`）。
- `Stat` 数值与趋势：`Stat::number(label, value)` 收 `impl Into<StatNumber>`，支持 `format_number`、`currency`、`prefix`/`suffix`、`trend(StatTrend)`、`trend_inverse`、`trend_label`、`url` 与 `loading(true)`。
- 倒计时指标：`Stat::countdown(label, deadline)` 接收 `SystemTime` 输出带 `x-data="kxedCountdown()"` 的 `<time role="timer">`，支持 `countdown_format`（`D`/`HH`/`mm`/`ss`）与到期动作 `countdown_finish(action)`。
- `ChartWidget`：统一由 Apache ECharts 6.1.0（`ECHARTS_VERSION`）经 `JsIsland` 按需驱动，支持 `Bar`、`Line`、`Area`、`Doughnut`、`Pie`、`Funnel`、`Heatmap`、`Sankey`、`Boxplot`、`Scatter` 与 `Custom`（原始选项逃生舱 `ChartWidget::echarts(option)`）；支持 `.option_patch(...)` 深合并、`.renderer(ChartRenderer::Canvas | Svg)`、`.theme(ChartTheme::Auto | Light | Dark)`（自动解析 `--kxed-*` 语义色令牌并实时跟随暗色切换）、`.on_click(...)` 与 `.on_legend_change(...)` 事件回传；`without_legend()` 隐藏图例，空数据展示 `.kxed-chart-empty`（`empty_message`）且不加载 ECharts 脚本。
- 单卡状态与时效：支持 `state(ViewState)`（`Widget::skeleton`）、`updated_at` 与 `stale(true)`（`data-kxed-stale`）；宿主（见[仪表盘页](FLY.md#仪表盘)）可注入 `WidgetStatus::with_retry`。

### 饼图、仪表盘与半圆进度

除柱线图外，SDUI 还提供实心饼图 `ChartKind::Pie`、阈值仪表盘 `GaugeChart`（同由 ECharts 6.1.0 渲染并附带无障碍 `role="meter"` / `aria-*` 属性）与轻量服务端 SVG 半圆进度 `SemiCircleProgress`。

按阈值区间变色的 `GaugeChart`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_detail.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/gauge
fn gauge(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        GaugeChart::make(68.0)
            .range(0.0, 100.0)
            .unit("%")
            .threshold(0.0, Color::Success)
            .threshold(60.0, Color::Warning)
            .threshold(85.0, Color::Danger),
    )
}
```

线形、环形、多段环、半圆进度与旋转加载指示：

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/progress
fn progress(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(Progress::make(64.0).label("上传")),
        ctx.render(
            Progress::make(40.0)
                .kind(ProgressKind::Circle)
                .label("构建"),
        ),
        ctx.render(
            RingProgress::make([RingSection::new(40.0, Color::Primary, "完成")]).label("发布"),
        ),
        ctx.render(SemiCircleProgress::make(72.0).label_position(SemiCircleLabelPosition::Center)),
        ctx.render(Spin::make().label("加载中")),
    ])
}
```

| 组件 | 关键配置与无障碍细节 |
| --- | --- |
| `ChartKind::Pie` / `ChartWidget::pie()` | 仅正数占位（和为 0 显示 `empty_message`），交互提示与图例由 ECharts 驱动；`slice_labels`（`SliceLabels::Percent` 或 `Value`）控制扇区标签格式 |
| `GaugeChart::make(value)` | 外层带 `role="meter"` 与 `aria-valuemin/max/now/text`；支持 `sweep`（`GaugeSweep::Half`/`ThreeQuarter`）、`range`、`unit`、`threshold`、`indicator`（`GaugeIndicator::Arc`/`Needle`）、`renderer` 与 `theme` |
| `SemiCircleProgress::make(value)` | `role="progressbar"`；支持 `orientation`（`Up`/`Down`）、`right_to_left()`、`thickness`、`width`、`fill_color`/`empty_color`、`text`、`label_position` |

- 主题变量：`ChartWidget` 与 `GaugeChart` 的 ECharts 驱动在浏览器运行时实时解析 `var(--kxed-*)` 语义令牌并随 `data-kxed-theme` 暗色切换自动重建；`SemiCircleProgress`（`progress.css`）读取 `--kxed-semi-circle-rail`、`-label`、`-linecap`、`-label-weight`。

### 高级分析图谱、热力图叠加层与客户端岛屿（JsIsland）

`ChartWidget` 内置转化漏斗（`ChartKind::Funnel`）、二维热力图（`ChartKind::Heatmap`）、流向桑基图（`ChartKind::Sankey`）、分布箱线图（`ChartKind::Boxplot`，含 `BoxplotGroup::from_samples` 自动四分位与 1.5*IQR 离群点计算）、二维散点/气泡图（`ChartKind::Scatter`）以及原始 ECharts 选项逃生舱（`ChartWidget::echarts(...)`）；页面点击与滚动触达叠加层由零第三方依赖的原生 Canvas 2D 组件 `HeatmapOverlay` 承担；需要接入其他自定义前端库时，可直接使用底层 `JsIsland` 桥接组件。

在线体验全部高级图谱与 270° 指针仪表盘（点击漏斗任一阶段可回传服务端）：

<!-- 不编译：摘自 examples/site/src/demos/sdui_charts.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/charts-advanced
struct AdvancedCharts {
    picked_stage: String,
}

impl Default for AdvancedCharts {
    fn default() -> Self {
        Self {
            picked_stage: "点击漏斗任意阶段可实时回传服务端".to_owned(),
        }
    }
}

impl LiveComponent for AdvancedCharts {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "pick_funnel_stage" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let detail = match &event.operation {
            ComponentOperation::Call { params, .. } => params.first().unwrap_or(&event.payload),
            _ => &event.payload,
        };
        let name = detail["name"].as_str().unwrap_or("未知阶段");
        let val = detail["value"].as_f64().unwrap_or(0.0);
        self.picked_stage = format!("服务端已收到点击：{name}（{val:.0}）");
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let funnel = ChartWidget::funnel()
            .id("demo-funnel")
            .heading("转化漏斗")
            .description(self.picked_stage.clone())
            .on_click("pick_funnel_stage")
            .labels(["访问", "加购", "下单", "支付"])
            .series(ChartSeries::new("人数", [1000.0, 460.0, 210.0, 148.0]).color(Color::Primary));
        let heatmap = ChartWidget::heatmap()
            .id("demo-matrix-heatmap")
            .heading("时段活跃热力图")
            .labels(["00h", "06h", "12h", "18h"])
            .series(ChartSeries::new("周一", [12.0, 38.0, 88.0, 64.0]).color(Color::Success))
            .series(ChartSeries::new("周三", [16.0, 44.0, 96.0, 74.0]).color(Color::Success))
            .series(ChartSeries::new("周五", [22.0, 51.0, 84.0, 92.0]).color(Color::Success));
        let sankey = ChartWidget::sankey()
            .id("demo-sankey")
            .heading("用户路径流向（桑基图）")
            .column_span(2u8)
            .sankey_nodes([
                SankeyNode::new("search", "搜索入口")
                    .column(0)
                    .color(Color::Primary),
                SankeyNode::new("direct", "直接访问")
                    .column(0)
                    .color(Color::Info),
                SankeyNode::new("docs", "文档阅读")
                    .column(1)
                    .color(Color::Success),
                SankeyNode::new("gallery", "组件体验")
                    .column(1)
                    .color(Color::Warning),
                SankeyNode::new("adopt", "接入项目")
                    .column(2)
                    .color(Color::Primary),
            ])
            .sankey_links([
                SankeyLink::new("search", "docs", 420.0),
                SankeyLink::new("search", "gallery", 180.0),
                SankeyLink::new("direct", "gallery", 260.0),
                SankeyLink::new("docs", "adopt", 290.0),
                SankeyLink::new("gallery", "adopt", 310.0),
            ]);
        let boxplot = ChartWidget::boxplot()
            .id("demo-boxplot")
            .heading("接口耗时分布（箱线图）")
            .y_axis_label("ms")
            .boxplot_groups([
                BoxplotGroup::from_samples("首页", &[12.0, 15.0, 18.0, 21.0, 24.0, 62.0])
                    .expect("samples"),
                BoxplotGroup::from_samples("列表", &[28.0, 34.0, 39.0, 45.0, 52.0, 118.0])
                    .expect("samples"),
                BoxplotGroup::from_samples("支付", &[44.0, 52.0, 60.0, 68.0, 79.0])
                    .expect("samples"),
            ]);
        let scatter = ChartWidget::scatter()
            .id("demo-scatter")
            .heading("热点密度气泡（散点图）")
            .x_axis_label("X px")
            .y_axis_label("Y px")
            .inverse_y()
            .intensity_color()
            .scatter_series(ScatterSeries::new(
                "点击热点",
                [
                    ScatterPoint::new(220.0, 140.0).weight(82.0).label("主 CTA"),
                    ScatterPoint::new(560.0, 260.0)
                        .weight(46.0)
                        .label("定价卡片"),
                    ScatterPoint::new(900.0, 190.0)
                        .weight(64.0)
                        .label("快速上手"),
                    ScatterPoint::new(420.0, 480.0)
                        .weight(28.0)
                        .label("文档入口"),
                ],
            ));
        let radar = ChartWidget::echarts(json!({
            "tooltip": { "trigger": "item" },
            "radar": {
                "indicator": [
                    { "name": "吞吐", "max": 100 },
                    { "name": "首屏", "max": 100 },
                    { "name": "类型安全", "max": 100 },
                    { "name": "内存", "max": 100 },
                    { "name": "扩展性", "max": 100 }
                ]
            },
            "series": [{
                "type": "radar",
                "areaStyle": { "opacity": 0.22 },
                "data": [{ "value": [94, 92, 98, 90, 95], "name": "kxed" }]
            }]
        }))
        .id("demo-radar")
        .heading("多维评分（原始 ECharts 选项）");
        let needle = GaugeChart::make(76.0)
            .id("demo-needle-gauge")
            .heading("集群负载（270° 指针仪表盘）")
            .unit("%")
            .sweep(GaugeSweep::ThreeQuarter)
            .indicator(GaugeIndicator::Needle)
            .threshold(0.0, Color::Success)
            .threshold(65.0, Color::Warning)
            .threshold(85.0, Color::Danger);
        ctx.render(
            Widgets::make()
                .widget(funnel)
                .widget(heatmap)
                .widget(sankey)
                .widget(boxplot)
                .widget(scatter)
                .widget(radar)
                .widget(needle),
        )
    }
}
```

在线体验原生 Canvas 2D 页面热力图叠加层（支持切换点击热力与滚动触达，点击热点回传服务端）：

<!-- 不编译：摘自 examples/site/src/demos/sdui_charts.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/heatmap-overlay
struct HeatmapOverlayDemo {
    mode: HeatmapOverlayMode,
    picked: String,
}

impl Default for HeatmapOverlayDemo {
    fn default() -> Self {
        Self {
            mode: HeatmapOverlayMode::Click,
            picked: "点击任意热点可回传原始坐标与命中次数".to_owned(),
        }
    }
}

impl LiveComponent for HeatmapOverlayDemo {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "overlay_mode_click" => self.mode = HeatmapOverlayMode::Click,
            "overlay_mode_reach" => self.mode = HeatmapOverlayMode::Reach,
            "inspect_overlay_point" => {
                let detail = match &event.operation {
                    ComponentOperation::Call { params, .. } => {
                        params.first().unwrap_or(&event.payload)
                    }
                    _ => &event.payload,
                };
                let label = detail["label"].as_str().unwrap_or("未命名区域");
                let count = detail["count"].as_f64().unwrap_or(0.0);
                let x = detail["x"].as_f64().unwrap_or(0.0);
                let y = detail["y"].as_f64().unwrap_or(0.0);
                self.picked = format!("命中热点：{label}（{count:.0} 次，坐标 {x:.0}, {y:.0}）");
            }
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let click_btn = if self.mode == HeatmapOverlayMode::Click {
            Action::make("overlay_mode_click")
                .label("点击径向热力")
                .primary()
        } else {
            Action::make("overlay_mode_click")
                .label("点击径向热力")
                .outlined()
        };
        let reach_btn = if self.mode == HeatmapOverlayMode::Reach {
            Action::make("overlay_mode_reach")
                .label("滚动触达热力带")
                .primary()
        } else {
            Action::make("overlay_mode_reach")
                .label("滚动触达热力带")
                .outlined()
        };
        let toolbar = HtmlDiv::new()
            .class("site-overlay-toolbar")
            .child(ctx.render(click_btn))
            .child(ctx.render(reach_btn))
            .child(
                HtmlSpan::new()
                    .class("site-overlay-status")
                    .child(Html::text(&self.picked))
                    .to_html(),
            )
            .to_html();
        let overlay = HeatmapOverlay::make("demo-page-heatmap")
            .heading("页面热力图叠加层（原生 Canvas 2D，零第三方依赖）")
            .mode(self.mode)
            .viewport(1280, 680)
            .palette(HeatmapPalette::Thermal)
            .radius(28.0)
            .fold_y(420)
            .on_point_click("inspect_overlay_point")
            .points([
                HeatmapPoint::new(260.0, 150.0, 96.0).label("主按钮：立即开始"),
                HeatmapPoint::new(290.0, 168.0, 74.0).label("主按钮周边"),
                HeatmapPoint::new(620.0, 210.0, 68.0).label("在线组件体验"),
                HeatmapPoint::new(980.0, 110.0, 52.0).label("顶栏搜索框"),
                HeatmapPoint::new(410.0, 350.0, 84.0).label("架构图放大"),
                HeatmapPoint::new(820.0, 390.0, 44.0).label("示例代码复制"),
                HeatmapPoint::new(560.0, 540.0, 32.0).label("首屏下方卡片"),
            ])
            .segments([
                ReachSegment::new(0.0, 170.0, 100.0).label("首屏导航与主视觉"),
                ReachSegment::new(170.0, 340.0, 86.0).label("核心特性区"),
                ReachSegment::new(340.0, 420.0, 72.0).label("首屏折线"),
                ReachSegment::new(420.0, 560.0, 49.0).label("深度能力对比"),
                ReachSegment::new(560.0, 680.0, 28.0).label("页脚入口"),
            ]);
        Html::fragment([toolbar, ctx.render(overlay)])
    }
}
```

| 组件 | 数据形态与渲染行为 |
| --- | --- |
| `ChartKind::Funnel` / `ChartWidget::funnel()` | 支持多条序列（每条一阶段）或单条多点序列配合 `labels`；按声明顺序渲染交互漏斗与悬停提示，可绑定 `.on_click(...)` 回传点击阶段 |
| `ChartKind::Heatmap` / `ChartWidget::heatmap()` | 每条 `ChartSeries` 代表一行、`labels` 代表列标签；自动生成交互 `visualMap` 连续色阶条并跳过非有限格 |
| `ChartKind::Sankey` / `ChartWidget::sankey()` | 通过 `SankeyNode`（支持 `column` 固定层级与显示名映射）与 `SankeyLink` 描述有向流量，自动过滤自环与非正流量并开启邻接高亮 |
| `ChartKind::Boxplot` / `ChartWidget::boxplot()` | 支持手填五数或 `BoxplotGroup::from_samples` 自动计算四分位并按 `1.5 * IQR` 分离离群点 |
| `ChartKind::Scatter` / `ChartWidget::scatter()` | 通过 `ScatterSeries` / `ScatterPoint` 描述二维坐标与可选气泡权重；支持 `inverse_y()`（页面坐标系）与 `intensity_color()`（热力连续着色） |
| `ChartWidget::echarts(option)` | 原始 ECharts JSON 选项逃生舱（雷达、K 线、双 Y 轴、地理图等），同享按需加载、令牌色解析、暗色切换、morph 保活与 `.option_patch(...)` 深合并 |
| `HeatmapOverlay::make(id)` | 原生 Canvas 2D 页面热力图叠加层（零第三方依赖、不加载 ECharts）：支持 `Click` 径向渐变热力与 `Reach` 滚动触达色带、`fold_y` 首屏线、同源或 HTTPS 白名单底图（`HeatmapBackdrop::Iframe` / `Image` / `Blank`）、`ResizeObserver` 等比缩放、透明度/显隐控制条与 `on_point_click` 热点回传 |
| `JsIsland::make(id, kind)` | 经 `.payload(&data)` 或 `.try_payload(&data)` 序列化防 `</script>` 注入转义的 JSON 载荷，生成确定性 FNV-1a 摘要 `data-livecell-island-hash`；支持 `.height(...)` / `.min_height(...)`（走 `css_length` 白名单）、`.on_event(...)` / `.on_events(...)` 声明允许回传的动作名与 `.script(...)` 挂载驱动脚本；内层挂载槽带 `data-livecell-ignore`，前端生命周期详见 [LIVECELL-COMPONENT 第 10.5 节](LIVECELL-COMPONENT.md#105-客户端岛屿-jsisland-与-registerisland) |

## 数据展示组件

数据展示组件同样在 `mount`、`event` 或只读 `query` 中准备好数据，在同步的 `render` 中输出 HTML。

以下示例用 `Timeline` 展示三条带时间与语义色的部署记录：

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/timeline
fn timeline(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Timeline::make().label("部署").items([
            TimelineItem::make("构建通过").time("09:00"),
            TimelineItem::make("已部署到预发布环境")
                .time("09:20")
                .color(Color::Success),
            TimelineItem::make("冒烟测试")
                .time("09:25")
                .color(Color::Warning),
        ]),
    )
}
```

以下示例用 `JsonView` 将嵌套 JSON 渲染为带路径复制按钮的可折叠树：

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/json-view
fn json_view(_ctx: RenderCtx<'_>) -> Html {
    render_json(
        &json!({"id": 42, "tags": ["新", "VIP"], "address": {"city": "柏林"}}),
        &JsonView::make().label("订单数据").expand_depth(2),
    )
}
```

| 组件 | 用途与常用配置 |
| --- | --- |
| `List` + `ListState` | 复用 `RecordSource` 的富条目列表，支持 `avatar`、`title`/`url`、`description`、`content`、`extra`、`actions`、`bordered` 与 `grid`/`grid_sm`/`grid_md`/`grid_lg` 卡片网格 |
| `Timeline` + `TimelineItem` | `<ol>` 时间线；支持 `time`/`datetime`、颜色、圆点、`mode`（`TimelineMode::Left`/`Right`/`Alternate`）、`side`、`reverse`、`pending` 与 `size`（见[尺寸表](#尺寸体系)） |
| `JsonView` / `render_json` | 只读 JSON 树（供 `JsonEntry`/`JsonColumn` 复用）；支持 `expand_depth`、`max_depth`/`max_items`/`max_string`/`max_nodes` 与 `data-json-path` 复制（`without_copy_paths()` 关） |
| `Kbd` | `Kbd::make("K")` 或组合键 `Kbd::keys(["Ctrl", "K"])`，渲染嵌套 `<kbd>` |
| `Highlight` / `highlight` | 转义前按字符不区分大小写匹配词组并包裹 `<mark>` |
| `Spoiler::make(key)` | 超出 `max_height` 时折叠内容并显示带 `aria-expanded` / `aria-controls` 的展开按钮 |

`List` 状态与分页细则：

- 查询与分页：`ListState::new(name, source)` 的 URL 参数、越界退页与分页模式校验同[表格](#表格)（不一致时记 `kxed::livecell` warn 日志）；`load_more()` 切换为「加载更多」模式，将已展开页数写入 `<name>_more`（上限 `MAX_MORE_PAGES`）。
- 多选与四态：`bulk_actions` 开启多选（存 `$list.<name>.selected`，通过 `selection(store)` 与 `clear_selection` 读写）；`data-list-state` 区分 `loading`、`empty`、`error`、`forbidden`（由 `forbid(message)` / `allow()` 切换），文案经 `ListTexts` 定制。

### 展示组件

`Badge`、`Tag`、`Indicator`、`Divider`、`Code` 与 `NumberFormatter` 是无状态纯展示组件，样式位于 `crates/livecell/assets/data-display.css`。

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/badges
fn badges(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(Badge::make("新").color(Color::Success)),
        ctx.render(Badge::make("内测").variant(BadgeVariant::Outline)),
        ctx.render(Badge::make("在线").color(Color::Danger).dot()),
        ctx.render(Tag::make("rust").color(Color::Primary)),
        ctx.render(Kbd::keys(["Ctrl", "K"])),
        ctx.render(Code::inline("cargo run")),
        ctx.render(Highlight::make("服务端驱动 UI").terms(vec!["驱动".to_owned()])),
    ])
}
```

| 组件 | 常用配置与行为 |
| --- | --- |
| `Badge::make(text)` | 支持 `color(Color)`、`size(Size)`（18/22/26px）与 `variant`（`BadgeVariant::Filled`/`Light`/`Outline`/`Dot`，`dot()` 为简写） |
| `Tag::make(text)` | 复用 `kxed-tag` 样式，支持 `color`、`size`；调用 `close_action(action)`、`close_arguments(values)`、`close_label`（默认 `Remove tag`）后渲染可点击移除按钮 |
| `Indicator::make(content)` | 在四角（`IndicatorPosition::TopEnd`/`TopStart`/`BottomEnd`/`BottomStart`）叠圆点或 `value(n)` 数字（超 `max` 99 显 `99+`，0 隐藏，`with_zero()` 显示，`label` 给读屏名） |
| `Divider` | `Divider::make()` 水平线（支持 `label` 与 `DividerLabelPosition::Left`/`Center`/`Right`）；`Divider::vertical()` 输出带 `aria-orientation="vertical"` 的垂直分隔线 |
| `Code` | `Code::inline(text)` 与 `Code::block(text)`（纯文本转义，`syntax(name)` 写 `data-language`，`copyable()` 加复用 `ElementKind::COPY_BUTTON` 的 `data-livecell-copy` 按钮） |
| `NumberFormatter::make(value)` | 服务端数值格式化（底层同 `format_number`），支持 `precision`、`group_separator`、`decimal_separator`、`prefix`、`suffix` 与 `currency(symbol)`，非有限数显示 `-` |

### Card

`Card` 提供带通栏标题栏、右上角 `extra`、封面图、单列正文、通栏分段 `CardSection`、底部操作区与骨架屏的内容容器。

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/card
fn card(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Card::make()
            .title("订单 #42")
            .extra(Badge::make("已支付").color(Color::Success).render())
            .child(Html::text("两份许可证，已于 8 月 31 日发出。"))
            .footer(Schema::new().component(Button::make("查看订单").outlined())),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Card, CardSection, Schema, Surface, TextInput};
use kxed_livecell::sdui::{Button, Html};

fn order_card(view_all_link: Html, cover_image_html: Html, details_schema: Schema, save_button: Button) -> Card {
    Card::make()
        .title("Order #42")
        .extra(view_all_link)
        .cover(cover_image_html)
        .schema(Schema::new().component(TextInput::make("note")))
        .child(CardSection::make().divided().schema(details_schema).render())
        .footer(Schema::new().component(save_button))
        .surface(Surface::Card)
}
```

- 外观与尺寸：`surface(Surface)` 控制外框（见[容器外观](#容器外观)），`hoverable()` 悬停抬升至 md 阴影，`size(Size)` 切换头部高度、字号与内边距（见[尺寸表](#尺寸体系)），`loading(closure)` 为真时仅将正文替换为 `Skeleton`。
- 分区排版：`extra` 始终贴头部行尾；正文为单列 grid（头像组、浮层锚点等块级元素勿放进 `<p>`）；`CardSection` 默认抵消内边距贴满卡片左右边缘，`inherit_padding()` 保留内边距，`divided()` 添加上下分隔线。

### Avatar 与 Image

`Avatar`、`AvatarGroup` 与 `Image` 用于展示头像与图片，图片地址统一经 `is_safe_href` 白名单校验，加载失败时通过 runtime 的 `data-livecell-hide-broken` 与 CSS 网格叠层回退至首字母或占位图（不使用违反 `script-src 'self'` 的内联 `onerror`）。

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/media
fn media(ctx: RenderCtx<'_>) -> Html {
    let people = [
        "Ada Lovelace",
        "Grace Hopper",
        "Alan Turing",
        "Edsger Dijkstra",
        "Barbara Liskov",
    ];
    Html::fragment([
        ctx.render(Avatar::make("Ada Lovelace").size(Size::Lg)),
        ctx.render(AvatarGroup::make().avatars(people.map(Avatar::make)).max(3)),
        ctx.render(
            Image::make("/favicon.svg", "kxed 标志")
                .dimensions(64, 64)
                .rounded(),
        ),
    ])
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Avatar, AvatarGroup, Image, ImageFit, Size};

struct Member { name: String, avatar_url: String }
struct Product { name: String, cover_url: String }

fn media(members: &[Member], product: &Product) {
    AvatarGroup::make()
        .avatars(members.iter().map(|member| Avatar::make(member.name.clone()).src(member.avatar_url.clone()).size(Size::Lg)))
        .max(5);

    Image::make(product.cover_url.clone(), product.name.clone()).fit(ImageFit::Cover).dimensions(320, 200).rounded().caption(product.name.clone());
}
```

- `Avatar` 与 `AvatarGroup`：`Avatar::make(name)` 提取首字母、`alt` 与哈希底色（`color` 覆盖），支持 `src`、`size`、`square()`；`AvatarGroup` 超 `max` 折为 `+k` 徽标，Tooltip 用 `sdui-avatar-more` 列出余项。
- `Image::make(src, alt)`：`alt` 必填，默认带 `loading="lazy"`；支持 `fit(ImageFit)`、`dimensions(width, height)`、带单位长度的 `radius(...)`、`rounded()`、`circle()`、包裹 `<figure>` 的 `caption(...)` 与失败占位 `fallback(...)`。

### 分页

`Pagination` 与 `PaginationState` 为脱离 `Table` 和 `List` 自定义取数的场景提供独立分页导航。

<!-- 不编译：摘自 examples/site/src/demos/sdui_data.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/pagination
struct Invoices {
    pager: PaginationState,
}

impl Default for Invoices {
    fn default() -> Self {
        let pager = PaginationState::new("invoices")
            .with_per_page(5)
            .per_page_options([5, 10])
            .with_total(48);
        Self { pager }
    }
}

impl LiveComponent for Invoices {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if self.pager.handle(&event, ctx).is_applied() {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        let (start, end) = self.pager.range();
        let rows = (start..=end).map(|number| {
            HtmlLi::new()
                .child(Html::text(&format!("发票 {number:03}")))
                .to_html()
        });
        Html::fragment([
            HtmlUl::new().children(rows).to_html(),
            ctx.render(
                Pagination::make(&self.pager)
                    .with_edges()
                    .with_total_count(),
            ),
        ])
    }
}
```

开启 `with_url()` 后，页码与条数同步到 `<name>_page` 与 `<name>_per_page` 查询参数（同页的 `Table`、`List` 与 `Pagination` 名称不可冲突）：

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

| 类别 | 方法与说明 |
| --- | --- |
| `PaginationState` | `new`、`with_per_page`、`per_page_options`、`with_total`/`with_page`、`with_url()`、`disable()`/`set_disabled`、`offset()`/`per_page()`、`set_total` |
| 事件与同步 | 页码发 `$pagination.<name>.$page`，条数写 `field:$pagination.<name>.per_page`；`apply` 返回 `PaginationEvent`（`Ignored`/`Unchanged`/`Changed`），`handle` 同步 store 与导航 |
| `Pagination` 外观 | `with_edges()`、`without_controls()`、`simple()`、`with_total_count()`/`total_text`、`without_size_changer()`、`hidden_on_single_page()`、`siblings`、`size` |

- 无障碍与定制：外层为带 `aria-label` 的 `<nav>`，当前页标 `aria-current="page"`，越界首末/上下页渲染为 `disabled` 按钮；文案由 `PaginationTexts` 替换，样式位于 `pagination.css`（槽位 `PAGINATION`、`PAGINATION_ITEM`）。

### 折叠、页签与步骤

`Collapse`、`Tabs`、`Wizard` 与 `FlowSteps` 用于组织分组折叠、多页签切换、分步表单向导与只读业务进度。

手风琴折叠面板（同时仅展开一项）：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/collapse
fn collapse(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Collapse::make("faq")
            .panel(
                CollapsePanel::make("billing", "计费是怎么算的？")
                    .content(Html::text("按席位、按月计费。")),
            )
            .panel(
                CollapsePanel::make("export", "可以导出数据吗？")
                    .content(Html::text("可以，支持 CSV 或 JSON。")),
            )
            .open(vec!["billing".to_owned()])
            .accordion(),
    )
}
```

支持方向键、Home 与 End 切换的页签：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/tabs
fn tabs(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Tabs::make("plan-tabs").tabs([
            Tab::make("概览").schema(Schema::new().component(Alert::info("一切运行正常。"))),
            Tab::make("动态").schema(Schema::new().component(Alert::success("今天已部署 3 次。"))),
            Tab::make("设置")
                .schema(Schema::new().component(TextInput::make("tabs_name").label("项目名称"))),
        ]),
    )
}
```

上方为可交互的 `Wizard` 分步表单，下方为只读的 `FlowSteps` 流转步骤条：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/steps
fn steps(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(
            Wizard::make("onboarding").steps([
                Step::make("资料")
                    .schema(Schema::new().component(TextInput::make("steps_name").label("姓名"))),
                Step::make("团队").schema(
                    Schema::new().component(TextInput::make("steps_team").label("团队名称")),
                ),
                Step::make("完成").schema(Schema::new().component(Alert::success("全部就绪。"))),
            ]),
        ),
        ctx.render(FlowSteps::make().label("订单").steps([
            FlowStep::make("已下单").status(StepStatus::Finish),
            FlowStep::make("已付款").status(StepStatus::Process),
            FlowStep::make("已发货").status(StepStatus::Wait),
        ])),
    ])
}
```

| 组件 | 状态管理与常用配置 |
| --- | --- |
| `Collapse` + `CollapsePanel` | 展开态存 `$collapse.<name>.<panel>`（`open(keys)` 设初值）；支持 `accordion()`、`live()`（`change` 解出 `CollapseChange`）、`extra`、`disabled`、`surface` 与 `size`（见[尺寸表](#尺寸体系)） |
| `Tabs` + `Tab` | 局部或 `persist_tab` 同步（`data-livecell-tabs`）；支持 `card()`、`editable_card`、`add_action`、`placement(TabPlacement)`、`extra`、`size`（`tabs.css`） |
| `Wizard` + `Step` | 带 `StepStatus`（`Finish`/`Process`/`Wait`/`Error`，`status_label`），支持 `vertical()`、`size`、`variant`（`Dot`/`Navigation`），键 `sdui-wizard-back`/`next` |
| `FlowSteps` + `FlowStep` | 只读步骤条（40rem 以下自动竖排）；`FlowStep::at(iso)` 输出本地化 `<time data-livecell-local-time>`，无时刻时用 `description(text)`，当前步标 `aria-current="step"` |

- 向导校验跳步与按钮联动：提交校验失败落在非当前步骤时，`Wizard` 自动切到首个出错步骤；表单外壳可通过 `observe_wizard(|| ...)` 读取 `WizardPosition { step, last }`，在到达末步前隐藏新建提交按钮或将编辑保存按钮降为描边次按钮。

## 树与 TreeSelect

`Tree` 是支持异步加载、搜索、多选勾选与拖拽排序的通用树组件，`TreeSelect` 是以树为下拉面板的表单选择字段；两者的节点与交互状态均由服务端的 `TreeState` 持有。

支持搜索、展开与父子联动勾选的树：

<!-- 不编译：摘自 examples/site/src/demos/sdui_data.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/tree
struct Files {
    tree: TreeState,
}

impl Default for Files {
    fn default() -> Self {
        let nodes = [
            TreeNode::new("docs", "docs").children([
                TreeNode::new("guide", "guide.md").leaf(),
                TreeNode::new("faq", "faq.md").leaf(),
            ]),
            TreeNode::new("src", "src").children([
                TreeNode::new("main", "main.rs").leaf(),
                TreeNode::new("lib", "lib.rs").leaf(),
            ]),
        ];
        Self {
            tree: TreeState::new("files", nodes)
                .checkable()
                .default_expanded(["docs"]),
        }
    }
}

impl LiveComponent for Files {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        match self.tree.handle(&event, ctx).await {
            TreeEvent::Ignored => Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            ))),
            _ => Ok(()),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(
                Tree::make(&self.tree)
                    .label("文件")
                    .searchable()
                    .with_lines(),
            ),
            HtmlP::new()
                .child(Html::text(&format!(
                    "已选：{}",
                    self.tree.checked().checked.len()
                )))
                .to_html(),
        ])
    }
}
```

结合异步 `TreeLoader` 懒加载子节点与拖拽移动持久化：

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

以树作为下拉面板的多选字段 `TreeSelect`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_data.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/tree-select
struct Regions {
    tree: TreeState,
}

impl Default for Regions {
    fn default() -> Self {
        let nodes = [
            TreeNode::new("asia", "亚洲").children([
                TreeNode::new("cn", "中国").leaf(),
                TreeNode::new("jp", "日本").leaf(),
            ]),
            TreeNode::new("eu", "欧洲").children([
                TreeNode::new("de", "德国").leaf(),
                TreeNode::new("fr", "法国").leaf(),
            ]),
        ];
        Self {
            tree: TreeState::new("regions", nodes).multiple(),
        }
    }
}

impl Regions {
    fn field(&self) -> TreeSelect {
        TreeSelect::make("regions_visited", &self.tree)
            .label("已访问")
            .searchable()
    }
}

impl LiveComponent for Regions {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        let field = self.field();
        if field.handle(&mut self.tree, &event, ctx).await.is_applied() {
            return Ok(());
        }
        Err(LiveError::not_found(format!(
            "unknown event {}",
            event.target
        )))
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(self.field())
    }
}
```

<!-- 不编译：最后一行写在 `event` 方法体里，引用所在组件的 `self.tree`、`event` 与 `ctx` -->
```rust,ignore
fn regions(state: &TreeState) -> TreeSelect {
    TreeSelect::make("region", state).label("Region").searchable().show_checked_strategy(ShowChecked::Parent)
}

// event 里：
regions(&self.tree).handle(&mut self.tree, &event, ctx).await;
```

| 类型 | 关键配置与状态协议 |
| --- | --- |
| `TreeNode` | `new(id, label)`（重复 id 保留首个）、`icon(Html)`、`disabled`、`leaf()`、`children(...)` 与未加载标记 `lazy()` |
| `TreeState` | `$tree.<名>`；含 `default_expand_all`/`default_expanded`、`loader(TreeLoader)`、`multiple()`、`without_selection()`、`checkable()`/`check_strictly()`、`draggable()` |
| `Tree` | 仅渲染已展开子树；支持 `searchable()`（写 `field:$tree.<名>.search`，上限 256 字符，命中词包裹 `kxed-tree-mark`）、`with_lines()`、`without_icon()`、`empty_message` 与 `no_match_message` |
| `TreeSelect` | `kxed-picker-root`（`role="combobox"`），含 `tree_select` 规则；支持 `show_checked_strategy(ShowChecked)`（`SHOW_ALL`/`SHOW_PARENT`/`SHOW_CHILD`）与 `kxed-tag-close` 标签 |

交互与无障碍细则：

- 动作与持久化：点击与手势发 `$tree.<名>.$toggle`、`$expand`、`$collapse`、`$select`、`$check` 或 `$move`（经 `validate_move` 返回 `TreeEvent::Move(TreeMove)`，落库后调 `apply_move` 与 `sync(ctx)`），状态按先序写回 `expanded`/`selected`/`checked`。
- 键盘与 ARIA：渲染标准 `role="tree"`、`role="treeitem"` 与 `role="group"`（单焦点 `tabindex="0"`），由 `kxed:tree` 扩展处理方向键、Home/End、Enter 选择、Space 勾选及按行高四分之一/二分之一划分的 `before`/`inside`/`after` 拖拽落点。

## 校验与提交面

`Rule` 统一声明 HTML 原生约束属性、客户端即时校验与服务端最终判定；`Dehydrator` 负责按 Schema 白名单清洗并导出可提交的字段数据。

不填直接点「注册」立即在浏览器端提示错误，填写合法邮箱与至少 8 位密码后提交到服务端：

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/validation
#[derive(Default)]
struct Signup {
    form: Value,
    saved: u32,
}

impl Signup {
    fn email() -> TextInput {
        TextInput::make("signup_email")
            .label("邮箱")
            .rule(Rule::required())
            .rule(Rule::email())
    }

    fn password() -> TextInput {
        TextInput::make("signup_password")
            .label("密码")
            .rule(Rule::required())
            .rule(Rule::min_length(8))
    }
}

impl LiveComponent for Signup {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(field) = event
            .target
            .strip_prefix("field:")
            .filter(|field| field.starts_with("signup_"))
        {
            self.form[field] = event.payload["value"].clone();
            return Ok(());
        }
        if event.target != "signup_submit" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        let validator = Validator::new()
            .field(&Self::email())
            .field(&Self::password());
        if validator.report(&self.form, ctx) {
            self.saved += 1;
            ctx.notify("success", format!("已注册 {} 次", self.saved));
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(Self::email()),
            ctx.render(Self::password()),
            ctx.render(Action::make("signup_submit").label("注册").primary()),
        ])
    }
}
```

规则直接链式声明在字段上：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn email() -> TextInput {
    TextInput::make("email")
        .label("Email")
        .rule(Rule::required())
        .rule(Rule::email())
        .live()
}
```

服务端在写库前通过 `Validator` 批量校验并将错误写入 `EventCtx::add_error`（仅需结果不写上下文时调 `run`、`run_as`、`run_in` 或 `is_valid`）：

<!-- 不编译：写在 `event` 方法体里，引用应用的 `filters` 模块、所在组件的 `self.form` 与 `ctx` -->
```rust,ignore
if !filters::validator().report(&self.form, ctx) {
    return Ok(());
}
```

| 模块 | 核心规则与用法 |
| --- | --- |
| 必填、长度与数值 `Rule` | `required`、`required_if_equals`、`required_unless_equals`、`min_length`、`max_length`、`size`、`min_value`、`max_value`、`between`、`multiple_of`、`numeric`、`integer` |
| 格式与枚举 `Rule` | `email`、`url`、`regex`、`alpha`、`alpha_num`、`alpha_dash`、`starts_with`、`ends_with`、`in_values`、`not_in` |
| 跨字段与自定义 `Rule` | `confirmed`、`same`、`different`、`accepted`、`declined`、`custom`、`custom_with_key` |
| HTML 属性映射 | 仅输出 `minlength`、`maxlength`、`min`、`max`、`pattern`、`step`、`inputmode` 与 `requires_value(ctx)` 判定的 `required`/`aria-required`（不改 `type`，`mark_as_required` 管星号） |
| 校验文案定制 | 占位 `:attribute` 依次取 `validation_attribute`、label、字段名；整条覆盖用 `Rule::message`，按键覆盖用 `Field::validation_message(Rule::key(), ...)` |
| `Rule::regex` | 对齐浏览器 `v` flag 整串匹配子集并编译为线性时间自动机（无环视、反向引用与 `\b`；上限：pattern 512 字符、文本 4096 字符、自动机 256 KiB） |
| `Validator` | `Validator::new().field(&x)` 逐个添加，或 `Validator::from_schema(schema)` 自动收集可见容器内全部字段（支持 `.without("name")` 与 `.schema(...)`，跳过 `visible(false)` 与 `$` 字段） |
| `Dehydrator` | 脱水：`sanitize_html` -> `trim` -> `strip_characters` -> `transform` -> `dehydrate_state_using`；水合：`after_state_hydrated` -> `format_state_using` |

- 空值判定：空值（缺席、`null`、纯空白串、空数组/对象；`false` 与 `0` 非空）仅触发 `required` 家族、`accepted`、`declined` 与 `custom`，其余规则直接放行。
- 集合与复制：集合与选项（`bind_values`）优先取 `FieldView::merge` 合并值（见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)）；`$field.duplicate` 仅复制已渲染子字段。
- 无障碍标签：外壳输出 `<label id="{name}-label" for="{name}">`（自动推导时加 `kxed-sr-only`）；`Select` 面板与 `<trix-editor>` 挂 `aria-labelledby`，`CodeEditor` 高亮层挂 `aria-hidden="true"`。

**服务端安全边界**（示例见 `examples/livecell-foundation` 的 `/a`）：

- 路径锁定：`disabled`/`disabled_if` 或 `readonly`/`readonly_if` 为真时登记路径锁定，浏览器对该路径及子路径的 `field:` 与 `$field.*` 写入按 `FieldApply::Dropped` 丢弃（组合字段同步隐藏增删改排按钮）。
- 提交面排除：`disabled`、`readonly`（外观见[交互状态](#交互状态)）与 `visible`/`visible_when` 为假（见[本地联动](#本地联动-visible_when)）的字段默认不进提交面（`Field::dehydrated` 返回 `None`）；显式 `.saved(true)` 保留时业务层仍须复核原记录。
- 非锁定开关与直传：`without_key_editing()`、`without_delete_button()` 仅隐藏按钮；`FileUpload::direct()` 须配 `verify_token(uploads.verifier())` 与 `ObjectStoreUploads`（见[直传对象存储](LIVECELL.md#直传对象存储)）。
- 表格与 Modal 隔离：`$table.<表>.selected` 限本页 key（重查标 `selection_stale`，`keep_selection_on_reload` 关闭，`read_query_string` 复位）；Modal 隔离在 `$modal:<key>`（`resolved_key`、`modal_form`）。

### 客户端校验

字段渲染时将与服务端判定严格等价的规则写入值载体元素的 `data-livecell-rules`（JSON 数组 `[{"rule", "value", "message"}]`），使浏览器在失焦与提交前即时反馈错误，且结论与服务端一致（见[客户端校验](#客户端校验)下表）：

| 规则名 | 来源 | 参数 | 判定 |
|---|---|---|---|
| `required` | 常量形式的 `required()` 声明与 `Rule::required` | 无 | 取值为空即失败 |
| `min_length`、`max_length` | `Rule::min_length`、`max_length` | 整数 | 文本按 Unicode 码点计，数组按元素数计 |
| `min`、`max` | `min_value`、`max_value`，`between` 展开成这两项并共用一条文案 | 数字 | 取值按十进制浮点解析，解析不出数字也算失败 |
| `pattern` | `Rule::regex`、`alpha`、`alpha_num`、`alpha_dash` | JS RegExp 源码 | 按 `v` flag 编译，整串匹配 |
| `email`、`url`、`numeric`、`integer` | 同名规则 | 无 | 与服务端 `is_email`、`is_url`、`number_of`、`is_integer` 同一定义 |

- 仅服务端判定：`size`、`multiple_of`、`starts_with`/`ends_with`、`in_values`/`not_in`、`confirmed`/`same`/`different`、`accepted`/`declined`、自定义规则、超子集的 `regex` 与条件必填（`required_if*`）不下发浏览器。
- 错误节点：字段固定渲染 `<p id="{name}-error" class="kxed-error" data-livecell-error-for="{字段路径}" role="alert" hidden>`，非载体触发器挂 `data-livecell-invalid-for` 同步 `aria-invalid`。
- 触发时机：失焦校验已改单字段；带 `data-livecell-validate` 的提交键（`render_form` 自动输出，作用域取 `<form>` 或 `data-livecell-validate-scope`）发送前校验可见字段并聚焦首个报错项，最终结论以服务端为准。

### 本地先行的渲染属性

选择类控件点击时，浏览器在发送请求前当帧先行更新值载体与选中样式，待服务端 morph 回执到达后对齐最终状态（引擎协议见 [LIVECELL.md 7.3](LIVECELL.md)）。内置组件已自动输出以下属性，自定义选择控件可按表接入：

| 属性 | 写在哪里 | 取值与作用 |
|---|---|---|
| `data-livecell-click` 加 `data-livecell-params` | 选项按钮 | `$field.select`、`$field.toggle` 或 `$field.date`（params 为 `[路径, 值]`），点击当帧写值载体并同步同路径选项的 `aria-*` 与 `data-livecell-selected` |
| `data-livecell-label` | 选项按钮 | 选中后写进显示框的文字；缺省取去空白 `textContent`，选项含图标或说明文字时必须显式指定 |
| `data-livecell-selected-label="<字段路径>"` | 显示选中项文字的元素 | `select` 与 `date` 点击后写入被点选项的 label（`input` 写 `value`，其余写 `textContent`），`toggle` 不改 |
| `data-livecell-invalid-for="<字段路径>"` | 不是值载体、但要同步 `aria-invalid` 的元素 | 例如 Select 的 combobox 触发器；客户端校验显示与清除错误时同步 `aria-invalid` |
| `data-livecell-optimistic="false"` | 选项按钮或 `data-livecell-update` 元素 | 跳过本地写值，只发命令，由服务端重画结果 |
| `data-livecell-update` 加 `data-livecell-update-value` | 按钮或表单控件 | 将非对象 JSON 值写进路径的值载体，并按值相等同步同路径元素的 `aria-*` 与 `data-livecell-selected` |
| `data-livecell-validate` | 提交按钮、Wizard 的下一步与完成、Fly 保存按钮 | 发送前校验作用域内可见字段，有错不发命令；作用域由 `data-livecell-validate-scope` 或最近的 `<form>` 界定 |

- 选项与载体：选项按钮须预渲染 `aria-selected`/`aria-checked`/`aria-pressed` 之一（路径不含 `field:`）；`DateTimePicker` 不写 `data-livecell-selected-label`；隐藏文本框载体须加 `data-kxed-carrier`。
- 跳过本地写值：切换日历视图、Wizard 跳步或发送 `{"$page": true}` 等意图对象时，应设 `data-livecell-optimistic="false"`。

### 本地联动 visible_when

当字段显隐仅取决于同页其他字段的值时，使用 `visible_when(Condition)` 或 `hidden_when(Condition)` 让浏览器当帧切换显示，省去服务端往返：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::*;

fn company() -> TextInput {
    TextInput::make("company")
        .label("Company")
        .required()
        .visible_when(Condition::field("kind").eq("business"))
}

fn tax_id() -> TextInput {
    TextInput::make("tax_id").hidden_when(Condition::field("kind").is_in(["personal", "other"]))
}
```

- 条件构造：`Condition::field(路径)` 支持 `eq(v)`、`ne(v)`、`is_in([..])`、`filled()`、`blank()`、`checked()` 及布尔组合 `and(..)`、`or(..)`、`not()`（`Repeater` 内写条目相对路径；比较兼容 `"1"` 与 `1` 及 `is_truthy` 真值集）。
- 双端求值：浏览器挂 `$get('<路径>')` 拼成的 Alpine CSP `x-show`（依赖字段须同页渲染载体）；服务端同步求值控制首屏 `display:none` 并在为假时跳过校验与提交面（与 `visible`/`hidden_if` 同用时须同时满足）。

## 编辑器字段

`RichText`、`CodeEditor` 与 `MarkdownEditor` 的字段值均为纯字符串，共享统一的 field store、校验规则与提交面，对应的前端脚本仅在页面实际渲染该字段时随 `Html` 按需加载。

以下示例展示 Trix 富文本、Prism 代码编辑器与服务端实时预览的 Markdown 编辑器：

<!-- 不编译：摘自 examples/site/src/demos/sdui_pickers.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/editors
fn editors(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(RichText::make("editors_body").label("正文").toolbar(&[
                RichTextTool::Bold,
                RichTextTool::Italic,
                RichTextTool::Link,
            ]))
            .component(
                CodeEditor::make("editors_snippet")
                    .label("代码片段")
                    .syntax(CodeSyntax::Rust)
                    .with_line_numbers()
                    .rows(5u16)
                    .value("fn main() {\n    println!(\"kxed\");\n}"),
            )
            .component(
                MarkdownEditor::make("editors_notes")
                    .label("更新说明")
                    .rows(5u16)
                    .value("## 说明\n\n- 预览由服务端渲染"),
            ),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{CodeEditor, CodeSyntax, MarkdownEditor, RichText, RichTextTool};

fn editors() {
    RichText::make("body").label("Body").toolbar(&[RichTextTool::Bold, RichTextTool::Italic, RichTextTool::Link]);
    CodeEditor::make("config").syntax(CodeSyntax::Toml).with_line_numbers().rows(20u16);
    MarkdownEditor::make("readme").label("Readme").rows(16u16);
}
```

| 字段 | 架构与常用配置 |
| --- | --- |
| `RichText` | Trix 2.1.19 + `richtext.css`，`kxedRichtext` 同步隐藏 input（见 [LIVECELL 6](LIVECELL.md#6-render-和-morph)）；`RichTextTool` 13 项 |
| `CodeEditor` | `kxedCodeEditor` + Prism 1.30.0 管高亮、`with_line_numbers()` 与缩进；`CodeSyntax` 含 `PlainText`（`language-none`）及 `Rust`/`Json`/`Bash`/`Sql`/`Python`/`Yaml`/`Toml` |
| `MarkdownEditor` | `.kxed-markdown-wrap` 带 400 ms 防抖 `LiveBinding::input()`，服务端用 pulldown-cmark（含表格、删除线、任务列表与 `kxed-fn-` 脚注）渲染预览；`markdown_to_html` 与 `markdown_body` 可独立展示 |

三条输出安全过滤规则：

- 富文本白名单：`sanitize_html`、`TextEntry::html()`、`Select::option_html()` 经 ammonia 仅留 `div`/`br`/`strong`/`em`/`del`/`a`/`h1`/`blockquote`/`pre`/`ul`/`ol`/`li`（`a` 限安全协议并剥离样式与脚本）。
- Markdown 过滤：丢弃全部原始 HTML 块与行内 HTML 标签，链接与图片仅放行 `http`、`https`、`mailto` 与无 scheme 相对路径（拦截 `javascript:` 与 `data:`）。
- 代码纯文本隔离：代码高亮始终写入 `textContent` 而非 `innerHTML`，并在 `kxed:morph.updated` 时重绘，杜绝脚本注入。

## 选择器字段

`Transfer`、`Cascader`、`Mentions` 与 `Autocomplete` 在服务端完成候选求值与过滤，共用 `pickers.css` 与 `.kxed-picker-root` 外壳，浏览器端（`combobox.ts`）仅处理浮层开合、键盘漫游与写回选中值。

级联选择、穿梭框、提及与自动补全：

<!-- 不编译：摘自 examples/site/src/demos/sdui_pickers.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/pickers
fn pickers(ctx: RenderCtx<'_>) -> Html {
    let ada = MentionOption::new("ada");
    ctx.render(
        Schema::new()
            .component(Cascader::make("pickers_region").label("地区").options([
                CascaderOption::new("asia", "亚洲").children([
                    CascaderOption::new("cn", "中国"),
                    CascaderOption::new("jp", "日本"),
                ]),
                CascaderOption::new("eu", "欧洲").children([CascaderOption::new("de", "德国")]),
            ]))
            .component(Transfer::make("pickers_features").label("功能").items([
                TransferItem::new("sso", "单点登录"),
                TransferItem::new("audit", "审计日志"),
                TransferItem::new("api", "API 访问"),
            ]))
            .component(
                Mentions::make("pickers_comment")
                    .label("评论")
                    .options([ada, MentionOption::new("grace")]),
            )
            .component(
                Autocomplete::make("pickers_city")
                    .label("城市")
                    .min_chars(0)
                    .suggestions(["柏林", "北京", "波士顿"].map(AutocompleteOption::new)),
            ),
    )
}
```

原生下拉、可搜索下拉、多选框组与单选组：

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/choices
fn choices(ctx: RenderCtx<'_>) -> Html {
    let plans = [
        SelectOption::new("free", "免费版"),
        SelectOption::new("team", "团队版"),
        SelectOption::new("enterprise", "企业版"),
    ];
    ctx.render(
        Schema::new()
            .component(
                Select::make("choices_plan")
                    .label("套餐")
                    .options(plans.clone())
                    .value("team"),
            )
            .component(
                Select::make("choices_search")
                    .label("可搜索")
                    .options(plans)
                    .searchable(),
            )
            .component(
                CheckboxList::make("choices_channels")
                    .label("渠道")
                    .options([
                        CheckboxOption::new("email", "邮件"),
                        CheckboxOption::new("sms", "短信"),
                        CheckboxOption::new("push", "推送"),
                    ]),
            )
            .component(Radio::make("choices_billing").label("计费").options([
                RadioOption::new("monthly", "按月"),
                RadioOption::new("yearly", "按年"),
            ])),
    )
}
```

| 字段 | 字段值 | 辅助 store 键 | 服务端校验 |
| --- | --- | --- | --- |
| `Transfer` | 目标侧 id 数组 | `{name}:search`、`{name}:page` | 只接受数据源里存在的 id；远程源用 `contains_with` |
| `Cascader` | 单选是路径数组，多选是路径数组的数组 | `{name}:active`、`{name}:search` | 路径必须沿当前树存在且未禁用；懒加载树用 `validate_path_with` |
| `Mentions` | 纯文本 | `{name}:mention` | 无额外规则 |
| `Autocomplete` | 自由文本 | 无 | 无额外规则 |

动态远程候选与校验钩子写法：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Autocomplete, Cascader, CascaderOption, Mentions, ShowChecked, Transfer, TransferItem};
use kxed_livecell::sdui::{AutocompleteOption, ClosureCtx, MentionOption};

fn load_page(_: &ClosureCtx<'_>) -> Vec<TransferItem> { Vec::new() }
fn member_exists(_: &str, _: &ClosureCtx<'_>) -> bool { false }
fn loaded_tree(_: &ClosureCtx<'_>) -> Vec<CascaderOption> { Vec::new() }
fn region_exists(_: &[String], _: &ClosureCtx<'_>) -> bool { false }
fn search_people(_: &ClosureCtx<'_>) -> Vec<MentionOption> { Vec::new() }
fn suggest_cities(_: &ClosureCtx<'_>) -> Vec<AutocompleteOption> { Vec::new() }

fn pickers() {
    Transfer::make("members").items_with(|ctx| load_page(ctx)).contains_with(|id, ctx| member_exists(id, ctx)).searchable().has_more(true);
    Cascader::make("region").options_with(|ctx| loaded_tree(ctx)).validate_path_with(|path, ctx| region_exists(path, ctx)).multiple().show_checked_strategy(ShowChecked::Child);
    Mentions::make("comment").prefixes(['@', '#']).options_with(|ctx| search_people(ctx));
    Autocomplete::make("city").options_with(|ctx| suggest_cities(ctx)).min_chars(2usize);
}
```

- 占位与颜色：`Select`、`TreeSelect`、`Cascader` 空值默认显 `sdui-select-placeholder`；可搜索单选 `Select` 为 `role="combobox"` 浮层，多选平铺；`ColorPicker::make(name)` 渲染带圆角色块预览与自定义色板浮层的 `#rrggbb` 取色器。
- `Transfer` 与 `Cascader`：`Transfer` 支持 `page_size`、`items_with` + `has_more` 与单向 `one_way`；`Cascader` 支持 `CascaderOption::lazy()`、`change_on_select`、`display_last_level` 及同 `TreeSelect` 的多选 `show_checked_strategy`。
- `Mentions` 与 `Autocomplete`：`Mentions` 键入触发符（默认 `@`）后更新 `{name}:mention`，服务端用 `MentionQuery::read` 解析候选；`Autocomplete` 将服务端候选渲染为支持键盘导航、加载与空状态（`role="status"`）的 `role="listbox"`。

### PinInput 与 MaskInput

`PinInput` 与 `MaskInput` 由可见编辑框加一个带 `hidden` 与 `data-kxed-carrier` 的文本 input 值载体组成，由 browser runtime 的 `pinMaskPlugin` 负责跳格、格式化并向载体派发 `input`/`change`。

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/pin-and-mask
fn pin_and_mask(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(PinInput::make("pin_code").label("验证码").length(6))
            .component(MaskInput::make("pin_phone", "(999) 999-9999").label("手机号")),
    )
}
```

- `PinInput::make(name)`：`role="group"` 内渲染 `length(n)` 格（默认 4，读屏名取 `sdui-pin-cell` 或 `cell_label`）；支持 `numeric()`、`alphanumeric()`、`mask()` 与 `without_one_time_code()`，内置 `pin_length` 与 `pin_charset` 规则。
- `MaskInput::make(name, mask)`：掩码中 `9` 为数字、`a` 为 ASCII 字母、`*` 为任意非控制字符、`\` 转义字面量；服务端自动注册 `mask` 规则，默认提交格式化字符串，`unmasked()` 改为仅提交槽位字符（占用 `dehydrate_state_using`）。`.on(...)` 绑定在可见输入框上，`$set` 更新载体后于下次渲染同步可见格。

### Rating、SegmentedControl 与 Chip

`Rating`、`SegmentedControl`、`Chip` 与 `ChipGroup` 均基于原生 radio 或 checkbox 组配合纯 CSS 实现，无需额外前端脚本即可获得完整键盘操作与 `Field` 状态支持。

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/rating-segmented-chip
fn rating_segmented_chip(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(
                Rating::make("rsc_score")
                    .label("评分")
                    .value("3")
                    .allow_clear(),
            )
            .component(
                SegmentedControl::make("rsc_view")
                    .label("视图")
                    .options([
                        SegmentedOption::new("list", "列表"),
                        SegmentedOption::new("board", "看板"),
                    ])
                    .value("list"),
            )
            .component(Chip::make("rsc_agree").label("共享使用数据"))
            .component(ChipGroup::make("rsc_colors").label("颜色").options([
                ChipOption::new("red", "红色"),
                ChipOption::new("blue", "蓝色"),
            ])),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Chip, ChipGroup, ChipOption, Rating, SegmentedControl, SegmentedOption};

fn choices() {
    Rating::make("score").count(5u16).allow_half().allow_clear();
    SegmentedControl::make("plan").options([SegmentedOption::new("basic", "Basic"), SegmentedOption::new("pro", "Pro")]).full_width();
    Chip::make("agree").label("Accept terms");
    ChipGroup::make("colors").options([ChipOption::new("red", "Red"), ChipOption::new("blue", "Blue")]).multiple();
}
```

- `Rating`：渲染 `role="radiogroup"`，字段值为分数字符串（如 `"3.5"`）；支持 `count(u16)`（默认 5）、`allow_half()`、`allow_clear()`、`color(Color)`、`size(Size)`，设为 `readonly()` 时输出静态 `role="img"`。
- `SegmentedControl`：单选分段控件，支持 `SegmentedOption::icon(Html)`、单项 `disabled()`/`disabled_if(...)`、`full_width()` 与 `size(Size)`。
- `Chip` 与 `ChipGroup`：药丸开关与选项组（样式见 `chip.css`）；`Chip` 为单个布尔勾选，`ChipGroup` 默认单选，`multiple()` 切换为多选。

### 日期字段

`DatePicker`、`DateTimePicker`、`TimePicker`、`RangePicker` 与 `ColorPicker` 均使用零浏览器原生弹窗的自定义浮层面板，字段值均为规范字符串。

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/dates
fn dates(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        Schema::new()
            .component(
                DatePicker::make("dates_due")
                    .label("截止日期")
                    .value("2026-09-05"),
            )
            .component(
                DateTimePicker::make("dates_meeting")
                    .label("会议时间")
                    .value("2026-09-05T14:30"),
            )
            .component(TimePicker::make("dates_time").label("时间").value("09:30"))
            .component(RangePicker::make("dates_range").label("住宿日期"))
            .component(
                ColorPicker::make("dates_color")
                    .label("主题色")
                    .value("#228be6"),
            ),
    )
}
```

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{CalendarLevel, DatePicker, DateRange, RangePicker};

fn dates(value: String) {
    DatePicker::make("born").calendar().min("2020-01-01").close_on_date_selection();
    DatePicker::make("period").level(CalendarLevel::Month).max("2026-12");
    DatePicker::make("founded").level(CalendarLevel::Year);
    RangePicker::make("stay").label("Stay").min("2026-01-01").clearable();
    let stay = DateRange::parse(&value).filter(DateRange::is_complete);
    let _ = stay;
}
```

- 三级日历面板：状态存 `{name}:month`（日、月 `month:YYYY`、年 `year:YYYY` 跨界格标 `data-kxed-outside`），选日发 `$field.select`/`$field.date`，翻页发 `$field.prev`/`next`。
- 粒度与边界：`level(CalendarLevel)` 切换月/年粒度，支持 `min`/`max`、`close_on_date_selection()`。
- 日历面板文案：支持替换 `month_view_label`、`year_view_label`、`previous_year_label`、`next_year_label`、`previous_decade_label`、`next_decade_label`、`month_labels` 与 `previous_month_label`。
- `RangePicker`：`YYYY-MM-DD/YYYY-MM-DD`（`DateRange::parse`），经 `dateRangePlugin` 写 `data-kxed-carrier`；含 `date_range*` 规则，支持 `start_label`/`end_label`、`disabled_start_if`/`end_if`、`clearable()`。

### TagsInput 与 PillsInput

标签与药丸数组输入统一由 `TagsInput` 提供，字段值为字符串数组，每个标签渲染为带 `kxed-tag-close` 移除按钮的 `kxed-tag`。

<!-- 不编译：摘自 examples/site/src/demos/sdui_fields.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/tags
fn tags(ctx: RenderCtx<'_>) -> Html {
    ctx.render(
        TagsInput::make("tags_topics")
            .label("主题")
            .tags(["rust", "livecell"]),
    )
}
```

| 能力 | 声明 |
| --- | --- |
| 按键把输入断成标签 | `split_keys(["Enter"])` |
| 移除单个标签 | 默认，`$field.remove` 带下标与 tag 本身 |
| 数量上限 | `max_tags(n)`，分隔键到上限失效，服务端规则 `max_tags` |
| 去重 | `unique()`，浏览器取值去重，分隔键丢弃重复草稿，服务端规则 `distinct_tags` |
| 清空 | `clearable()`，有值且可编辑时以 `$field.select` 写成空数组 |
| 候选 | `suggestions([...])`，走原生 datalist |

- 分隔与判重细节：输入文本也可按 `separator` 切分，退格在空输入框中移除末项；`unique()` 输出 `data-livecell-unique`，服务端规则按去除首尾空白后的文本判重。

## 面板与导航

SDUI 提供三段式应用外壳、多级导航树、全局搜索与页面级仪表盘布局；上层 Fly 在此基础上封装 Panel 注册、Resource 路由与账户流程。

### 页面文案与 Document

页面元信息、HTML 文档槽位、明暗主题切换与顶栏账户菜单由以下组件协作管理：

| 组件 / 类型 | 作用与核心配置 |
| --- | --- |
| `PageChrome` / `Document` | `PageChrome::capture` 采标题；`Document` 收 `main`、`sidebar`、`topbar`、`breadcrumb`（`DocumentError::DuplicateSlot`）与 `set_body_attribute` |
| `ThemeSwitch` | 顶栏按钮（`kxed-theme-switch-trigger`），切换 Light/Dark/Auto 并写 `THEME_ATTRIBUTE`（`data-kxed-theme`）与 `THEME_STORAGE_KEY`（`kxed-theme`），首屏由同步 `theme.js` 防闪白 |
| `ViewerProfile` | 宿主在 `mount` 调 `set_viewer_profile`、`render` 调 `with_viewer_profile` 注入（见 [FLY.md 的 Panel](FLY.md#panel)），子组件由 `viewer_profile()` 读取 |
| `UserMenu` | 共用 [Menu](#menu) 漫游（同名设 `key`）；`UserMenu::from_profile` 展示 `kxed-user-menu-avatar` 与角色副标题 |
| `TenantSwitcher` | `from_profile` 支持导航式（`path_template`/`url_using`/`external()`/`more(Link)`）与 POST 式 `submit_to(TenantSubmit::new(action, csrf))`（读 `csrf_token(&session)`） |

### 容器外观

`Section`、`Fieldset`、`Card`、`Collapse`、`Tabs` 与 `Infolist` 统一通过 `.surface(Surface)` 设置外框风格（输出 `data-kxed-surface`）：

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/surfaces
fn surfaces(ctx: RenderCtx<'_>) -> Html {
    let section = |title: &'static str, surface| {
        Section::make(title)
            .surface(surface)
            .schema(Schema::new().component(Placeholder::make("surface_note").content("区块内容")))
    };
    Html::fragment([
        ctx.render(section("卡片", Surface::Card)),
        ctx.render(section("填充", Surface::Filled)),
        ctx.render(section("朴素", Surface::Plain)),
    ])
}
```

| `Surface` | 中文 | 外观 |
|---|---|---|
| `Card` | 卡片 | 分隔线色描边、md 圆角、`--kxed-surface` 底色、xs 阴影与内边距 |
| `Plain` | 无边框分组 | 没有描边、底色、阴影与外围内边距，标题与内容之间保留分组间距，相邻分组之间用细分隔线区分 |
| `Filled` | 浅底填充 | 没有描边，`--kxed-subtle` 浅底、md 圆角与内边距 |
| `Auto`（缺省） | 自动 | 最外层按 `Card` 渲染，嵌在 `card`、`filled` 或 `auto` 容器里按 `Plain` 渲染 |

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{Card, Fieldset, Schema, Section, Surface, TextInput};

fn profile_card() -> Card {
    Card::make().title("Profile").child(
        Section::make("Contact")
            .surface(Surface::Plain)
            .schema(Schema::new().component(TextInput::make("email")))
            .render(),
    )
}

fn filled_group() -> Fieldset {
    Fieldset::make("Address").surface(Surface::Filled).compact()
}
```

- 自动去重：`Auto` 由 CSS 选择器在外层有框容器内自动降级为 `Plain`，避免卡片套卡片（显式嵌套两个 `Surface::Card` 会在开发期报错）。
- 组件差异：`Section` 与 `Fieldset` 支持 `compact()`；`Tabs` 的 `surface` 控制整体外框（不影响改页签头的 `Tabs::card()`）；`Infolist` 在 `Card`/`Filled` 下用 `density(TableDensity)` 调整疏密。

### 布局与导航

`PanelLayout` 提供包含侧栏、顶栏、多标签页栏与响应式内容区的应用骨架，主导航位置由 `navigation_mode(NavigationMode)`（输出 `data-kxed-layout`）决定：

| 取值 | 桌面 | 48rem 以下 |
| --- | --- | --- |
| `Side`（缺省） | 侧栏放整棵导航，顶栏放折叠键、面包屑与工具区 | 侧栏是抽屉 |
| `Top` | 顶栏横跨整行放品牌位、横排导航与工具区，无侧栏；放不下的入口收进「更多」下拉 | 横排导航隐藏，折叠键打开整棵导航抽屉；`fixed_sidebar` 与 `without_sidebar` 不生效 |
| `Mix` | 顶栏放一级入口，侧栏切换显示当前入口的子导航段，无子项时不出侧栏 | 一级入口换到顶栏第二行横向滚动，侧栏是抽屉 |

导航权限裁决是异步过程，必须在 `mount` 中调用 `Navigation::resolve` 预先生成可见导航树（公开无权限导航可用同步的 `resolve_public`）：

<!-- 不编译：`LiveComponent` 的 `mount` 方法体，引用所在组件的 `self.navigation`、`self.access` 与应用的 `navigation()` -->
```rust,ignore
async fn mount(&mut self, ctx: &mut MountCtx<'_>) -> LiveResult {
    self.navigation = navigation().resolve(&self.access, ctx.viewer(), ctx.path()).await?;
    Ok(())
}
```

| 组件 / 能力 | 关键配置与运行行为 |
| --- | --- |
| `PanelLayout` 外壳 | `width(ContentWidth)`；含 `topbar_start`/`end`、`sidebar_header`/`footer`、`header_action`、`without_fixed_header`、`fixed_sidebar`、`without_sidebar` |
| 侧栏折叠 | 展开 256px、折叠 64px、顶栏 56px（`kxedSidebar` 写 `data-kxed-sidebar` 存 `SIDEBAR_STORAGE_KEY`/`sidebar_scope`，窄屏写 `data-kxed-drawer`） |
| 首字徽记与分组折叠 | 折叠态生成 `kxed-nav-initial` 与 `sdui-navigation-badge` 说明；`NavigationGroup::collapsible()`/`collapsed()` 由 `kxedNavGroup` 持久化 |
| `Brand` 与骨架 | `Brand` 含 `logo_image*`、`wordmark_image*`；`NavigationItem`/`Link::skeleton`、`Table::route_skeleton()` 写 `data-kxed-skeleton`（`RouteSkeleton`） |
| `tabs_bar()` 多标签栏 | 由 `kxedTabsBar` 在 `TABS_STORAGE_KEY`（`kxed-tabs` 或 `tabs_bar_scope`）记录访问路径并切换（不保活实例），首个导航项固定为不可关闭的首页，溢出显示横向滚动箭头 |
| `Navigation` 裁决 | `NavigationAccess`（并发 `NAVIGATION_CONCURRENCY` = 8，`navigation_access`/`AllowAllNavigation`）配 `authorize_with`（`data-kxed-active`/`trail`） |
| `NavigationBadge` | 支持同步计数，或调 `deferred()` 后通过 `navigation_badge_target`、`navigation_badge_html`、`navigation_badge_name_target`、`navigation_badge_name_html` 异步 morph 推送 |
| `Breadcrumb` / `SubNavigation` | `Breadcrumb::from_navigation` 自动提取路径（超 5 段折叠中间层至 Tooltip，`link_at` 可改写链接）；`SubNavigation` 在内容区顶部渲染二级页签导航 |
| `GlobalSearch` | `GlobalSearchState`（`MAX_SEARCH_CHARS`、`DEFAULT_MIN_LENGTH`）调 `GlobalSearchSource::search`/`search_loader`（`SearchResult`），`kxedSearch` 响应 `⌘K` |
| `FusedGroup` | 将一组相邻控件与按钮去除内侧圆角拼成一体，通过 `label(..)` 设置 `aria-label` |
| `Dashboard` | 分 header/body/footer 排布 widget，支持 `data(Value)`/`set_data` 与整页 `state(ViewState)`/`set_state`/`view_state()`/`status_view`（单卡状态见[只读详情与仪表盘](#只读详情与仪表盘)） |
| `ResourcePage` | 提供标题、页头动作与 `status(Html)`，配合 `FormState` 与 `render_form` 承载表单页（CRUD 约束见 [Fly](FLY.md)） |

## 认证表单

认证表单组件仅负责登录、两步验证（TOTP）与独立账户页面的界面渲染和字段校验；密码哈希、RFC 6238 计算、会话签发与自助找回流程由宿主应用或 Fly 认证服务实现。

| 组件 | 用途与关键配置 |
| --- | --- |
| `LoginForm` | 含 `username`、`password`（走敏感 `TextInput::password()`）与 `remember`（对接 `LoginOptions::remember`，见[认证配置](../../plugins/docs/AUTH.md#配置)） |
| `TotpChallengeForm` | 6 位数字验证码表单，带 `inputmode="numeric"`、`autocomplete="one-time-code"` 与 `Rule::regex("[0-9]{6}")` |
| `TotpSetupForm` | 绑定两步验证表单，展示只读可复制且不进提交面的密钥与 otpauth URI、外部传入的 `qr(Html)` 二维码插槽及带 `Rule::accepted()` 确认框的恢复码列表 |
| `TotpDisableForm` | 关闭两步验证表单，校验当前密码或验证码二选一（错误统一挂在密码字段上） |
| `SimplePage` | 登录等非侧栏页面的居中窄面板外壳（`wide()` 放宽至 44rem）；上述四个表单均提供 `schema()`、`validator()` 与 `submit(Action)` |
| `AccountPage` | 原生账户页：`document(csrf)` 注入令牌；支持 `brand`、`Layout::theme_script()`、`headless()`、`user` 与 `workspace` + `card(label, html)` |
| `AccountForm` / `AccountInput` | 组装原生 POST 表单与字段，`AccountInput` 区分 `new_password`、`current_password`（默认带可访问显隐切换）、`checkbox`、`helper` 与 `error` |

- 运维找回边界：框架不内置邮件发送通道，不提供邮件重置密码或邮件 MFA；Fly 应用可通过运维命令 `fly user password` 与 `fly totp reset` 重置凭证，详见 [Fly 账户运维命令](FLY.md#账户运维命令)。

## 表单和动作状态

`FormState::scoped(modal_scope(key))` 捕获对应 Modal 字段（写错误渲染 `.kxed-modal-error` 并保留弹窗）；普通表单忽略 `$table`/`$modal`，`Table` 提供 `row_action`/`bulk_action` 与 `row_actions`/`bulk_actions`。

### 绑定 procedure 的动作

通过 `Action::run(procedure)` 或 `Popconfirm::run(procedure)` 可将动作直接绑定到 `#[mutation]` 生成的 procedure，并交由 `ActionSet` 统一管理权限投影、快照复核与调用（启动注册时自动核对名称与类型，见 [LIVECELL 的调用 procedure](LIVECELL.md#调用-procedure)）：

| 阶段 / 方法 | 行为与约束 |
| --- | --- |
| 构造期约束 | `ActionSet` 的 `row`/`bulk`/`page` 注册（`key_field` 默认 `id`）；`.run` 禁混写 `.arguments`/`.metadata`，动态集合在 `procedure_uses()` 返回 `actions.procedure_uses()` |
| 渲染前 `collect` | `table.load()` 后调 `actions.collect(&table, ctx.procedures()).await?` 记录快照并执行 `admit_many` 过滤，产出 `row_actions()`、`bulk_actions()`、`page_actions()` |
| 事件期 `handle` | `actions.handle(&event, ctx, &table).await?` 重新校验可见性、禁用态与实时 `admit_many` 权限，核对本页快照 key 后按单行 `{<key_field>: key}` 或批量 `{ids: [..]}`（合并 Modal 字段）调用 procedure |
| 返回值 `ActionOutcome` | `Done` 与记录已消失的 `Reload` 均需重新 `load` 与 `collect`；`Failed` 已自动将错误写入 `$modal:<key>` 或通知；`Ignored` 表示非本组动作事件 |

### 绑定 procedure 的表单

`Schema::bind(create_order)` 将表单绑定至 mutation，校验规则集中在 procedure 的 input 结构体（garde）上声明，禁止在字段上重复写 `.rule(..)`（否则构造时 panic；`Rule` 仅用于未绑定 procedure 的独立表单）：

- 提交与即时校验：`form.call(&schema, ctx).await?` 按 Schema 脱水（可能隐藏项写 `Option<T>`）并调 procedure；`form.apply(&event)` 认领更新后调 `form.validate(&schema, ctx).await?` 仅校验已触碰字段；动态表单由 `schema.procedure_uses()` 登记。
- 远程选项 `Select::remote`：以 `OptionsInput { search, page, values }` 取 `Collection`，调 `form.options` 响应 `field:<name>:search` 与 `$field.loadMore`，写 `<name>:options`/`_more` 并返 `form.state()`。
- 选择器远程候选：`Transfer`、`Cascader`、`Mentions` 与 `Autocomplete` 均提供同名 `remote(query)` 入口。

`Rule` 映射（`rule_parity.rs`）：`required`/`min_length`/`max_length`/`size` 对 `length`，`min_value`/`max_value`/`between` 对 `range`，`email`/`url` 同名，`regex`/`alpha*` 对 `pattern`，`starts_with`/`ends_with` 对 `prefix`/`suffix`。

| `Rule` | 在 input 上的写法 |
|---|---|
| `numeric`、`integer` | 字段类型写数字或整数，表单字符串转不过去是 rule 为 `type` 的违例 |
| `multiple_of` | `custom` 校验函数 |
| `in_values`、`not_in` | 取值写成 enum，或 `custom` |
| `accepted`、`declined` | 字段类型写 `bool`，`custom` 要求为真或假 |
| `confirmed`、`same` | `matches(<另一字段>)` |
| `different`、`required_if_equals`、`required_unless_equals` | 结构体级 `custom`，读同一 input 的另一字段 |

以下写法在 `Rule` 与 garde 间存在默认语义差异，迁移时需显式对齐：

| 差异 | `Rule` | garde |
|---|---|---|
| 不带模式的 `length` | 按字符计 | 按字节计，中文一个字算 3；与 `Rule` 对齐时写 `length(chars, ..)` |
| `pattern` | 整串匹配（HTML `pattern` 语义） | `Regex::is_match`，只要有一段匹配就通过；要整串匹配时自己写 `^` 与 `$` |
| `alphanumeric` | `alpha_num` 只认 ASCII 字母与数字 | 按 Unicode 判定，中文与带重音的字母也通过；只要 ASCII 时用 `pattern(r"^[A-Za-z0-9]+$")` |

此外，`Rule::email` 拒绝无点号域名（如 `a@b`），而 garde 的 `email` 接受；若要求域名必含点号需在 garde 上额外叠加 `pattern`。

### 列表 procedure 作为表格数据源

在 `mount` 或 `event` 中通过 `ProcedureRecordsExt` 调用 `ctx.records(list_orders)?` 即可将列表 query procedure 直接作为 `TableState` 的数据源（Fly 回收站等额外参数通过 `ProcedureRecords::with_input` 注入）：

| `TableQuery` | `ListInput` |
|---|---|
| `search`、`column_searches` | `search`、`col_search` |
| `sort` | `sort`（一个 `SortKey`） |
| `group`、`filters`、`tree_parent` | `group`、`filters`、`parent` |
| `pagination`（页码或游标）、`per_page` | `page` 或 `after`、`per_page` |
| `visible_columns`、`column_order`、`density`、`capabilities` | 不进 input：只影响展示，可排序、可筛选的列由服务端的 `ListSpec` 判定 |

- 错误映射与适用边界：输出的 `Collection` 经 `record_page` 转为 `RecordPage`，报错经 `record_failure` 映射为表格四态（403 无权限、404 空页、校验与冲突为不可重试错误、其余为可重试错误）；需要分组汇总、树形子行或展开行预取的表格请继续实现自定义 `RecordSource`。

## 反馈

反馈组件用于呈现操作前说明、加载进度与操作结果，均为不自行取数、不轮询的同步 `SchemaComponent`（样式由 `feedback.css` 与 `progress.css` 按需加载）。

提示条、可关闭提示条、空态与输入骨架：

<!-- 不编译：摘自 examples/site/src/demos/sdui_display.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/feedback
fn feedback(ctx: RenderCtx<'_>) -> Html {
    Html::fragment([
        ctx.render(Alert::info("每小时自动部署一次。")),
        ctx.render(Alert::success("备份已完成。").closable()),
        ctx.render(
            EmptyState::make()
                .title("还没有发票")
                .description("第一笔订单完成后，发票会显示在这里。"),
        ),
        ctx.render(Skeleton::input()),
    ])
}
```

按交互阶段选用反馈组件：

- 操作前：纯文本说明统一用 `Tooltip`（仅 `<option>` 与 SVG `<title>` 用原生；自定义调 `ActionChrome::wrap_tooltip`、`PreparedColumn::wrap_cell_tooltip`）；含操作用 `Popover`，不可逆确认用 `Popconfirm`。
- 操作中：命令在途用 `Spin` 或 `LoadingOverlay` 的 `while_loading(targets)`，首屏未就绪用 `Skeleton`，耗时超 2 秒的操作用 `Progress` 展示进度并提供取消入口。
- 操作后：成功用自动消失的 `Notification::success`，字段报错走校验提示，区块失败用 `Alert`，后台任务失败用常驻的 `Notification::danger`，长流程终态汇总用 `ResultView`。

独立 SDUI 页面在布局骨架中放入 `OfflineNotice::make()` 即可在断线超 1 秒时自动显示底部重连提示条（Fly Panel 已内置，见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)）：

<!-- 不编译：写在 `render` 方法体里，引用所在组件的 `layout` -->
```rust,ignore
use kxed_livecell::sdui::{OfflineNotice, Schema};

Schema::new().component(OfflineNotice::make()).component(layout)
```

内容区块可通过 `StatusView` 按 `ViewState` 统一分发加载、空态、报错、403 与 404 视图：

<!-- 不编译：写在 `render` 方法体里，引用所在组件的 `self.state`、`self.table` 与应用的 `orders_table` -->
```rust,ignore
use kxed_livecell::sdui::{Schema, StatusView, ViewState};

StatusView::make(self.state.clone()).content(Schema::new().component(orders_table(&self.table))).retry("reloadOrders")
```

| 组件 | 常用配置与行为细节 |
| --- | --- |
| `Alert` | 支持 `Success`、`Info`、`Warning`、`Error` 四类及 `description`、`actions`、`banner`、`without_icon`；`closable()` 用局部状态隐藏，`close_action(name)` 额外通知服务端 |
| `EmptyState` | 提供图标、标题、说明与 `actions` 引导下一步，`simple()` 切换紧凑形态 |
| `Skeleton` | 默认标题加三行段落，支持 `with_avatar`、`rows`（<= 12）、`round`、`active`、`size(Size)`、`loading(false)` 与自由组合块 `Skeleton::blocks` |
| `Progress` / `RingProgress` | `Progress` 支持线形、`Progress::circle` 与 `Progress::dashboard`（钳制 `0..=100`，满百默认 `Success`，支持 `steps(n)` 与多段 `section`）；`RingProgress` 渲染多段圆环与 `center` 内容 |
| `Spin` / `LoadingOverlay` | 服务端由 `Spin::spinning(bool)` / `LoadingOverlay::visible(bool)` 控制，客户端在途由 `while_loading(targets)` 控制；`Spin` 支持 `label`、`tip`、`silent()` |
| `ResultView` | `ResultStatus` 含 `Success`/`Error`/`Info`/`Warning`/`Forbidden`/`NotFound`/`ServerError`（带 `kxed-result-code`），支持 `extra`、`content` 与 `page_heading()` |
| `StatusView` | 将 `ViewState`（`Ready`/`Loading`/`Empty`/`Error`/`Forbidden`/`NotFound`，`result_status()` 转 `ResultStatus`）映射为对应视图，支持 `retry` 与 `retry_label` |
| `OfflineNotice` | 带 `OFFLINE_ATTRIBUTE`（`data-livecell-offline`），文案键 `sdui-offline`/`sdui-offline-detail`（`offline-notice.css`，自动避让 `--kxed-offline-notice-block-size`） |
| `Notification` | 调 `send` 或 `notify`（见[事件之外通知用户](LIVECELL.md#事件之外通知用户)），由 `notification_renderer()`/`NotificationTheme` 渲染 |

- `Notification` 级别与存活：含 `LEVEL_INFO`、`success`、`warning`、`danger`（`danger` 常驻，其余 5 秒消失，可用 `duration` 或 `persistent()` 调整）；同屏上限 `DEFAULT_NOTIFICATION_LIMIT`（5 条，`NotificationTheme::limit(n)` 可改）。
- 通知无障碍与多节点：关闭键读屏名取 `sdui-notification-close`（见[界面语言](#界面语言)）；多节点集群下经 relay 校验封印并扇出（见 [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出)）。

## 浮层

浮层内容由服务端预先渲染，开合、焦点与键盘退出由 runtime 内置的 Alpine CSP 组件（`kxedDisclosure`、`kxedPicker`、`kxedDrawer`、`kxedHover`、`kxedMenu`、`kxedSubmenu`）与 `kxed:picker-keys` 委托扩展管理，模态打开期间通过 `:root[data-kxed-scroll-lock]` 锁定背景滚动，样式位于 `overlay.css` 与 `menu.css`（进出场动画见[设计系统的动效表](#动效)）。

悬停或键盘聚焦触发的 `Tooltip`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/tooltip
fn tooltip(ctx: RenderCtx<'_>) -> Html {
    ctx.render(Tooltip::make(
        "悬停或用键盘聚焦时显示",
        Button::make("悬停我"),
    ))
}
```

轻量二次确认气泡 `Popconfirm`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/popconfirm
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

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        Html::fragment([
            ctx.render(Popconfirm::make("reset_cache").label("清除缓存")),
            HtmlP::new()
                .child(Html::text(&format!("已清除 {} 次", self.resets)))
                .to_html(),
        ])
    }
}
```

侧滑表单面板 `Drawer`：

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/drawer
fn drawer(ctx: RenderCtx<'_>) -> Html {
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
| `Drawer::make(key)` | `DrawerPlacement`、`OverlaySize`；存 `$drawer.<key>`（`DRAWER_FIELD_ROOT`/`drawer_field`），含 `live()`、`open_in`/`close_in`、`close_after`、`non_modal()` |
| `Popconfirm::make(action)` | 不可逆操作就地 `alertdialog` 确认，动作参数仅挂在确认按钮上，同页重复时用 `key` 区分，仅在目标匹配且校验通过时收起 |
| `Popover` | 点击展开非模态 `role="dialog"` 面板，失焦、点击外部或按 Escape 收起 |
| `HoverCard::make(key, target)` | 悬停或聚焦展开预览卡，默认延时 `--kxed-delay-hover-open`/`close`（100 ms），可用 `open_delay`/`close_delay` 覆盖 |
| `Tooltip` | `Tooltip::make(text, component)` 或 `Tooltip::html`（亦供 `ActionChrome::tooltip` 复用，见[反馈](#反馈)）；非聚焦目标调 `focusable()`，重复出现设 `key` |
| `Affix` | 视口吸附容器（`kxed-affix-container`，偏移写 `--kxed-affix-offset`），支持 `StickyTop`、`StickyBottom`、`FixedStart`、`FixedEnd` |

- 方位定位：`OverlayPlacement`（`Bottom`/`Top`/`Start`/`End`）写 `data-placement`，支持 CSS anchor positioning 时逃逸 `overflow` 裁切，旧浏览器 40rem 以下贴底展开。
- 关闭控制：Drawer（事件由 `DrawerToggle::from_event` 解析）与 Modal 均支持 `without_close_on_escape`、`without_close_on_backdrop` 与 `without_close_button`。

### Menu

`Menu::make(label)` 渲染支持方向键漫游、快捷键提示、子菜单与行内二次确认的无障碍下拉菜单（`ActionGroup::overflow(n)` 与 `menu()` 底层同样复用它）。

<!-- 不编译：摘自 examples/site/src/demos/sdui_layout.rs，官网在代码块上方运行这段源码 -->
```rust,ignore demo=sdui/menu
fn menu(ctx: RenderCtx<'_>) -> Html {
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

- 触发器与方位：触发按钮复用 `ActionChrome`（或用 `trigger(html)` 自定义内容），`MenuPlacement` 支持 `BottomStart`、`BottomEnd`（默认）、`TopStart`、`TopEnd`，多行复用时设 `key`，`size(Size)` 同步控制触发器与菜单项档位；无任何可见菜单项时整组隐藏。
- `MenuItem` 类型：支持 `action(Action)`、`link(Link)`、`popconfirm(Popconfirm)`（贴边用 `OverlayPlacement::Start`）、`group`、`divider()`、`submenu`；可加 `danger()` 与提示 `shortcut(text)`（按键由 `Action::keybinding` 注册）。
- 键盘漫游：由 `kxedMenu`、`kxedSubmenu` 与 `data-livecell-menu` 扩展处理方向键循环、首字母跳转、Home/End、右方向键展开子菜单与 Escape 归还焦点。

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

- 节点与配置：`AnchorLink::new(id, title)` 支持 `child`/`children` 嵌套；`Anchor` 支持 `direction(AnchorDirection)`（`horizontal()`）、`variant(AnchorVariant)`、`offset(px)`、`sticky()`、`active(id)` 与 `key`。

## 界面语言

SDUI 内置 `en`、`hi` 与 `zh-CN` 三份 Fluent（FTL）文案目录（`kxed_livecell::sdui::i18n::SOURCES`），所有内置缺省文案（`sdui-*` 键）在渲染与事件校验时按页面语言自动解析。

调用 `viewer_locale()` 后，数值与货币按访问者当前语言由 ICU4X 格式化（详见 [kxed-i18n 的数字、金额与日期](../../i18n/README.md#数字金额与日期)）：

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{NumberColumn, Stat};

let revenue = Stat::number("Revenue", 1234.5).currency("USD").viewer_locale();
let amount = NumberColumn::make("amount").currency("USD").viewer_locale();
```

| 场景 | API 与查找规则 |
| --- | --- |
| 应用文案注册 | `Builtin::new`（`I18nError::Duplicate`），调 `with_messages` 叠在 `catalog_builder()` 上（见 [Livecell 界面语言](LIVECELL.md#界面语言)） |
| 文案回退顺序 | 先查应用目录当前页面语言 -> SDUI 内置目录 -> 英文兜底；浏览器 runtime 的六组 `livecell-*` 提示由引擎按相同顺序注入（见 [Livecell 内置提示的文案](LIVECELL.md#内置提示的文案)） |
| 上下文读取 | 各 `*Ctx` 实现 `PageLanguage`，传给 `MESSAGES.text`、`Builtin::text_with`、`BuiltinMessage::text`、`RecordError::localized_message`、`Validator::run_localized` |
| 页面外语言 | 脱离上下文用 `MountCtx::language()` 或 `Language::from(locale)`（见 [Livecell 页面之外的界面语言](LIVECELL.md#页面之外的界面语言)） |
| `Builtin` 与 `Text` | `Builtin::text` 查内置与应用目录（`i18n::builtin_text`）；`Text::resolve`/`ctx.t` 仅查应用目录（`i18n::app_text`），解析 `sdui-*` 需调 `ClosureCtx::text(&text)` |
| 通知与校验 | `NotificationTheme` 解 `sdui-notification-close`（含 `close_label`、`render_localized`、`new_localized`）；`FormState::submit` 与 `Validator::report` 按页面语言输出 |

## 设计系统

SDUI、Fly 与自定义扩展共用同一套面向高密度操作界面的设计系统，全部设计变量集中定义在 `crates/livecell/assets/tokens.css`（取值见 [Livecell 主题 token](LIVECELL.md#主题-token)，与 Paper 设计稿同名同值）。

### Token 分层

组件样式仅允许引用语义层与组件层变量，禁止手写颜色、几何尺寸、字号、时长或层级字面量，也不得自建 `@keyframes`（门禁细则见 [CSS token 检查](#css-token-检查)）：

| 层 | 内容 | 谁能引用 |
|---|---|---|
| 基础 | `--kxed-<color>-0..9`、`--kxed-space-*`、`--kxed-font-size-*`、`--kxed-line-height-*`、`--kxed-radius-*`、`--kxed-shadow-*`、`--kxed-duration-*`、`--kxed-ease-*` | 只有语义层 |
| 语义（状态色） | `--kxed-primary`、`-danger`、`-success`、`-warning`、`-info` 及其 `-hover`、`-light`、`-light-color`、`-text`、`-fg` | 组件只引用语义层 |
| 语义（表面与控件） | `--kxed-body`、`-surface`、`-subtle`、`-border`、`-divider`、`-muted`、`-disabled*`、`--kxed-control-*`、`--kxed-z-*`、`--kxed-motion-*` | 组件只引用语义层 |
| 组件 | `--kxed-button-height`、`--kxed-button-px`、`--kxed-check-size`、`--kxed-switch-width`、`--kxed-pill-height`、`--kxed-input-height`、`--kxed-table-cell-y/x` 等 | 只由 `data-kxed-size` 或 `data-density` 赋值 |

### 尺寸体系

全库控件共用 `Size` 四档枚举（`Xs`、`Sm`、`Md` 缺省、`Lg`），通过 `Size::apply` / `Size::data_value()` 写入 `data-kxed-size="xs|sm|lg"`（`Md` 省略）；浮层面板宽度使用五档 `OverlaySize`（`Sm`、`Md`、`Lg`、`Xl`、`Full`）写入 `data-kxed-overlay-size`。

- 继承与隔离：`data-kxed-size` 仅作用于控件自身或字段外壳、表格工具条、分页条等直接宿主，Modal/Drawer 宽度、Wizard 步骤条与 Card/Timeline 外壳档位不会污染内部正文控件；`Xs` 仅将输入与按钮类高度收至 24px（字段内小按钮 16px），其余视觉元素与 `Sm` 同档。

| 控件 | sm | md（缺省） | lg | 圆角 | 字号与行高 | 说明 |
|---|---|---|---|---|---|---|
| Button、ActionGroup 触发器、工具条按钮、筛选 summary、LightFilter 触发器 | 30 | 36 | 42 | `--kxed-radius` 4 | sm 12、md 14、lg 16，行高 1，字重 600 | 高读 `--kxed-control-height-*`（xs 为 24），内边距读 `--kxed-button-px-*`；筛选触发器读工具条 `--kxed-input-height` |
| TextInput、Select、Textarea 最小高、DatePicker、NumberInput、TagsInput、TreeSelect、Autocomplete、Cascader、ColorInput、PinInput、搜索与账户输入 | 30 | 36 | 42 | 4 | sm 12/20、md 14/22、lg 16/24 | `box-sizing: border-box`，高度读 `--kxed-input-height`，左右内边距读 `--kxed-input-px` |
| DatePicker 月历的日期格子、月份与年份格子、标题与导航按钮 | 30 | 36 | 42 | 4 | 14 | 最小高读字段外壳 `--kxed-input-height`（xs 为 24）；面板宽至少 17.5rem，不随触发框拉伸 |
| SegmentedControl（含主题切换） | 30 | 36 | 42 | 外壳与指示块 4 | 同输入 | 外壳内边距 4，选项高等于 control-height 减 8 |
| 字段标题 label | - | - | - | - | 14/22，字重 500，三档不变 | 字段档位只改控件本身；hint、说明与错误固定 12/20 |
| Checkbox、Radio、表头全选、Cascader 与 Tree 勾选 | 16 | 20 | 24 | 4 / 50% | 选项文字与旁侧 label 同输入 | 边长读 `--kxed-check-size`（以 `input.kxed-checkbox` 为准）；不在字段里取 md，菜单内取 sm |
| Switch 轨道 | 32×16 | 38×20 | 46×24 | pill | - | 宽读 `--kxed-switch-width-*`，高读 `--kxed-check-size-*`，定义于 `components.css` |
| Badge、Tag、Pill、计数徽章、TagsInput、Cascader 与 TreeSelect 的已选项 | 18 | 22 | 26 | `--kxed-radius-pill` | 12（lg 14），字重 600 | 左右内边距 6 / 8 / 12，xs 与 sm 同档，读 `--kxed-pill-*`；已选项随字段外壳档位 |
| Avatar | 26 | 38 | 56 | 50%（`square()` 4） | sm 12、md 14、lg 20 | `--kxed-avatar-size-*`，xs 与 sm 同档；`UserMenu` 触发器头像取 sm |
| Spin 加载环 | 22 | 36 | 44 | 50% | - | `--kxed-spin-size-*`，环宽是边长的 1/8，xs 与 sm 同档 |
| Progress 线型轨道 | 4 | 8 | 12 | 4 | - | 轨道高读 `--kxed-space-1/2/3`，xs 与 sm 同档 |
| Progress 环形与仪表盘、RingProgress | 80 | 120 | 160 | - | 中心文字 20 | 外框宽读 `--kxed-ring-size-*`，xs 与 sm 同档 |
| Descriptions 无边框条目间距（行/列） | 8/16 | 16/24 | 24/32 | - | - | 无格子时生效，xs 与 sm 同档；`Surface::Card` 与 `Surface::Filled` 用 `density(TableDensity)` |
| Chip | 30 | 36 | 42 | pill | 同输入 | 高度读 `--kxed-input-height`；药丸画在 label 上，校验失败时未选中药丸换危险色边框 |
| Rating 星号 | 16 | 20 | 24 | - | 字号即星号边长 | `--kxed-rating-size` 取 `--kxed-font-size-md/lg/xl`，xs 与 sm 同档 |
| Skeleton 按钮与输入占位 | 30 | 36 | 42 | 4 | - | 读 `--kxed-input-height`，与替代的控件同高；xs 是 24 |
| Pagination 页码 | 30 | 36 | 42 | 4 | 14 | 页码、条数下拉与跳页输入同档，xs 高 24；表格底栏固定 sm |
| 图标按钮（关闭、页签关闭与新增、Tag 移除、清空） | 22 | 28 | - | 4（Tag 内 50%） | - | `--kxed-icon-button-*`；Tag 移除取 xs 18，页签关闭与清空取 sm，其余取 md |
| 字段内小按钮（Repeater/KeyValue/Builder 条目键、文件行动作、密码显隐键） | 22 | 28 | 34 | 4 | 同输入，字重 600 | 高为字段 `--kxed-input-height` 减 `--kxed-space-2`，xs 是 16 |
| Tabs 页签 | 30 | 36 | 42 | 顶部两角 4 | sm 12、md 14、lg 16，行高 1 | 高读 `--kxed-control-height-*`（xs 为 24），横向内边距 sm 12、md 16、lg 24、xs 8 |
| 下拉菜单项 | 30 | 32 | 40 | 4 | sm 12/20、md 14/22、lg 16/24 | 分别读 `--kxed-control-height-sm`、`--kxed-row-height-dense`、`--kxed-row-height-default`，横向内边距 12 |
| Combobox 选项、Transfer 行 | - | 32 | - | 4 | 14/22，字重 400 | `--kxed-row-height-dense`，纵向内边距 5、横向 12 |
| 树行 | - | 32 | - | 4 | 14/22，字重 400 | `--kxed-row-height-dense`，横向内边距 8，缩进与展开键另算 |
| Slider | 16 | 20 | 24 | 拇指 50%、轨道 pill | - | 拇指读 `--kxed-check-size`，轨道高为拇指 3/10；RTL 下已选段从右起画 |
| 侧边导航项 | - | 40 | - | 4 | 14/22 | `--kxed-row-height-default` |
| 表格行内操作 | - | 22 | - | 4 | 14 | `--kxed-control-height-compact` 的 ghost 按钮；空态与报错区动作（`.kxed-table-state-actions`）按自身档位显示 |
| Wizard 步骤序号 | 24 | 32 | 40 | 50% | sm 12、md 14、lg 16 | `--kxed-step-icon`，xs 与 sm 同档 |
| 折叠面板标题行 | 30 | 32 | 40 | 外框 md 8 | sm 12/20、md 14/22、lg 16/24 | 分别读 `--kxed-control-height-sm`、`--kxed-row-height-dense`、`--kxed-row-height-default`（xs 同 sm） |
| Card 头部最小高 / 内边距 | 40 / 12 | 48 / 16 | 56 / 24 | md 8 | 标题 sm 14/22、md 16/24、lg 20/28 | 读 `--kxed-card-header-height-sm/md/lg`（extra 控件保持 md），左右内边距 `--kxed-space-3/4/5` |
| Timeline 圆点 | 16 | 20 | 24 | 50% | sm 12/20、md 14/22、lg 16/24 | 圆点读 `--kxed-timeline-bullet-size-sm/md/lg`，条目最小高读 dense/default/comfortable，间距 16/24/32 |
| Modal | 380 | 440 | 620，xl 780 | md 8 | - | 内边距 24，shadow-xl，与 Drawer 共用宽度阶梯 |
| Drawer | 380 | 440 | 620，xl 780，full | 0 | - | 头部最小高 60（`--kxed-drawer-header-height`），上下内边距 16px |

- 按压反馈：按钮、图标键、分页与分段选项按下读 `--kxed-press-shift`（下移 1px）与 `--kxed-press-tint`（条目行仅叠底色；禁用、只读与选中页/分段不响应，定义于 `buttons.css` 与 `segmented.css`）。
- 行内样式约束：行内 `style` 同样禁止手写几何字面量（如圆形图片挂 `kxed-infolist-image-circle` 读 `--kxed-radius-pill`）。

表格、列表与带格子的 Descriptions 行高由 `TableDensity`（输出 `data-density`）控制，与控件尺寸相互独立（嵌套紧凑表可显式调用 `toolbar_size(Size::Sm)` 收紧工具条控件）：

| `TableDensity` | `data-density` | cell 内边距（纵/横） | 行高（含 1px 分隔线） | 用途 |
|---|---|---|---|---|
| `Small` | `small` | 8/8 | 39 | 嵌套表、侧栏表 |
| `Middle`（缺省，`TableDensity::default()`） | `middle` | 12/8 | 47 | 后台列表，Fly 列表页 |
| `Large` | `large` | 16/16 | 55 | 内容稀疏的独立表 |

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

字号限定五档：`--kxed-font-size-xs`（12，辅助与标签）、`sm`（14，正文、控件与表格）、`md`（16，区块标题）、`lg`（20，页面标题）、`xl`（24，指标数值）；字重仅取 400、500（名称列、选中页签）与 600（按钮、表头、徽章），`1px` 仅用于描边。

### 颜色、圆角、阴影与焦点

- 主次按钮与链接形态：`Button`、`Action` 与 `Link` 缺省均为中性 `Color::Default`，仅显式调用 `primary()` 或 `color(Color::Primary)` 时呈主色（单区最多一个主按钮）。`Link` 默认为正文文字链，调用 `.button()`（或设置 `size`/`variant`/`outlined`/`ghost`/`light`）后切换为按钮外观。

| 表面 | 圆角 | 阴影 |
|---|---|---|
| 控件、Popover、Menu、Combobox、Notification、Tooltip | 4 | 贴地无阴影；浮层 shadow-md；Notification shadow-lg |
| Card、Widget、列表卡片 | md 8 | shadow-xs |
| 查询区、表单 Section、Fieldset、折叠面板、Fly 详情纸面、Stat 指标卡 | md 8 | 无 |
| Modal、会话过期弹窗 | md 8 | shadow-xl |
| Drawer | 0 | shadow-xl |

- 边框分工：卡片、分组、侧栏/顶栏分隔线、条目框与页签底轨统一用 `--kxed-divider`；输入框、按钮与浮层外框用 `--kxed-border`（悬停态用 `--kxed-border-hover`）。
- 焦点环规则：非文本控件聚焦显 `--kxed-focus-outline`（偏移 `--kxed-focus-offset` 或防裁切的 `--kxed-focus-offset-inset`）；文本输入与原生 `<select>` 仅换主色边框（`.kxed-input-wrap` 看 `:focus-within`，独立框看 `:focus`）。

### 层级

叠放层级统一使用 `--kxed-z-*` token，自下而上依次为：`sticky`（吸顶）、`topbar`（Panel 顶栏）、`sidebar`（窄屏侧栏）、`overlay`（Modal 与 Drawer）、`dropdown`（锚点下拉浮层）、`notification`（通知栈）、`tooltip`（悬停说明）、`expired`（会话过期弹窗）。

- 防裁切：承载子 Schema 的容器（Modal、Drawer、Card、Collapse、RichText、直角 `Surface::Card` Infolist）不设 `overflow: hidden`；滚动表格在支持 CSS anchor positioning 时以 `position: fixed` 让浮层越出滚动区。
- 叠放上下文：局部上下文内可用 `0..=9` 加 `isolation: isolate` 排先后；吸顶容器内的 Modal 打开期间自动抬升至 `overlay` 层以盖住顶栏与表头。

### 动效

所有组件动画引用 [Livecell 主题 token](LIVECELL.md#主题-token) 定义的曲线与 class 对（进入取 ease-out、离开取 ease-in；系统开启减少动态效果时时长 token 自动归零，仅保留 1.6s 慢速旋转加载指示）：

| 交互 | 进入 | 离开 | 写法 |
|---|---|---|---|
| Modal | 面板与遮罩 slow ease-out-circ 淡入，面板从 0.96 放大 | mid ease-in-back 反向 | `kxed-modal-enter`、`kxed-modal-leave` 与 `kxed-modal-hidden`（`transitionend` 后移除） |
| 会话过期提示 | 与 Modal 同档淡入，面板从 0.96 放大 | 不离开，出口是重新加载 | `@starting-style` |
| Drawer | slow ease-out 从所在边滑入，遮罩淡入 | slow ease-in 向同侧滑出 | `kxed-drawer-enter`、`kxed-drawer-leave` 与 `kxed-drawer-hidden` |
| Popover、Popconfirm、HoverCard | mid 淡入加缩放，原点指向触发器（RTL 左右对调） | fast | `kxed-motion-zoom-*` |
| 下拉、菜单与选择器面板 | mid 从触发边展开 | fast 收回 | `x-show` 加 `kxed-motion-slide-*`；Mentions 用 `hidden` 加 `@starting-style` 与 `allow-discrete` |
| 侧栏可折叠导航分组 | mid 从分组头向下展开 | fast 收回 | 条目列表 `x-show` 加 `kxed-motion-slide-*` |
| 窄屏侧栏 | 侧栏 mid 滑入，遮罩 mid 淡入 | 侧栏同档滑出，遮罩 mid 淡出 | 侧栏用 `panel.css` `transform` 过渡；遮罩用 `kxed-motion-fade-enter/leave` |
| Tooltip | fast 淡入加缩放，延时 `--kxed-delay-hover-open/close` | fast 淡出加缩放 | `kxed-motion-zoom-*`，进出均为 fast |
| 通知 | mid ease-out 从右侧滑入（40rem 以下自下而上） | 反向 `kxed-fade` 淡出并收拢高度 | 进入用 `@starting-style`；morph 移除前写 `data-state="leaving"` 等 `animationend` |
| Alert 关闭 | - | mid ease-in 淡出并收拢高度 | `x-transition` 的 leave |
| Spoiler 展开与收起 | mid 从折叠高度展开到内容高度 | 同档收回折叠高度 | `max-height` 在 `--kxed-spoiler-max` 与 `max-content` 间配合 `interpolate-size: allow-keywords` 过渡 |
| Collapse、Section、JsonView、表格列设置与筛选面板 | mid 高度从 0 到 auto，箭头同步旋转 | 同档反向 | `::details-content` 加 `interpolate-size: allow-keywords` |
| Repeater 与 Builder 条目折叠 | mid ease-in-out 高度从 0 到 auto 并淡入 | 同档反向 | `x-show` 加 `kxed-item-body-enter/leave/hidden` |
| Tree 展开与收起 | 新子层 `kxed-slide` 纵向展开（mid ease-out-quint） | 子层 fast 反向收拢高度 | `tree` 扩展暂留收起子层并写 `data-state="leaving"` 与 `inert`，`animationend` 后移除 |
| Tabs | 指示条 slow 滑向新页签，面板 fast 淡入 | 旧面板直接隐藏 | 指示条元素读取 `--kxed-ink-left` 与 `--kxed-ink-width` |
| 按钮 hover 与按下 | fast，ease-out | - | `transition` 含 background-color、border-color、color 与 transform |
| 按钮忙碌 | 超过 `--kxed-delay-busy` 显示对应 `--kxed-icon-size-*` 旋转圈 | 结束立即恢复 | runtime 写 `aria-busy`，见 [LIVECELL 委托属性](LIVECELL.md#alpine-csp-子集) |
| 表格刷新与页面导航 | 超过 `--kxed-delay-busy` 后遮罩 mid 淡入；导航显示顶栏进度条与骨架 | 立即消失 | `data-kxed-busy` 加 `transition-delay: var(--kxed-delay-busy)` |
| 新增与删除记录 | 新行 primary-light 底色 slow 淡回透明 | 删除行直接移除 | 新行带 `data-livecell-added` |
| 拖拽排序 | 被拖行透明度 0.5，落点画 2px 主色线 | drop 后立即消失 | `data-kxed-dragging` 与 `data-kxed-drop-position` |
| 页面导航转场 | 不做 | - | 保持页面切换直达高效 |

### 交互状态

所有可交互组件按适用性实现下表中的视觉样式与 ARIA 状态（正文对比度 >= 4.5:1，图形状态 >= 3:1，纯图标按钮必带 `aria-label` 与 Tooltip）：

| 状态 | 规则 |
|---|---|
| hover | default 与 outline 用 `--kxed-default-hover`，行用同值，`--kxed-duration-fast` |
| active | 按钮、表格工具条的筛选与列设置 summary、LightFilter 触发器下移 1px，底色深一级；其余可点控件与条目行见尺寸表说明 |
| focus-visible | 见上文焦点规则 |
| disabled | 统一用 `--kxed-disabled`、`--kxed-disabled-color`、`--kxed-disabled-border` 与 `cursor: not-allowed`，不用透明度 |
| readonly | 外框换 `--kxed-readonly` 底色，文本控件仍可聚焦复制；选择类控件渲染为 `disabled` 加 `data-kxed-readonly="true"` |
| busy | `aria-busy` 加 `aria-disabled`（不设原生 `disabled`），往返超 `--kxed-delay-busy` 才显示忙碌态 |
| selected | primary-light 底加 light-color 文字；页签 2px 主色底线、字重 500；分页当前页是主色 filled |
| invalid | 外框 `--kxed-danger`；未勾选 Checkbox/Radio/Switch 轨道换危险色边框；下方 12px `--kxed-danger-text`，挂 `aria-invalid` 与 `aria-describedby` |
| loading | 首屏用等尺寸 Skeleton；已有数据时叠局部遮罩加 `aria-busy`，保留旧数据不跳版 |
| empty、filtered-empty、error、forbidden | 分开渲染：首次使用给新建动作，筛选为空给清除筛选，读取失败给重试，无权给返回路径 |

- 选择类只读：`choice_control_attributes(ChoiceControlKind)` 输出 `disabled` 与 `data-kxed-readonly="true"`（见 [LIVECELL-COMPONENT 3.4](LIVECELL-COMPONENT.md#34-控件属性与-wrap)）；`Cascader`/`TreeSelect`/`RichText` 挂 `aria-readonly`。

### 新组件检查清单

1. Rust 类型名沿用 SDUI 既有命名体系。
2. 工具条与行内控件接入 `Size` 并读取 `--kxed-control-height-*`；非输入控件使用尺寸表既有高度。
3. 间距只用 `--kxed-space-*`，字号与行高只用对应 token，字重只取 400、500、600。
4. 颜色只用语义 token（暗色由 `light-dark()` 自动派生），圆角、阴影按表面类型取值，层级只用 `--kxed-z-*`。
5. 补齐适用的交互状态样式与 ARIA 属性，禁用态不使用透明度。
6. 开合组件成对配置进出场动效 class 与 token，不新建 `@keyframes`。
7. 按需提供加载、空态、错误、无权限四态及对应下一步动作。
8. 前端表达式仅使用 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)，CSS 类名不与现有组件冲突。
9. 补充 Rust 渲染单测（属性、ARIA、`data-kxed-size`）与浏览器 e2e 用例（尺寸、明暗主题、窄屏无溢出、axe 无障碍通过）。
10. 在 Paper 组件页同步绘制三档尺寸 × 状态矩阵与动效说明卡。

### CSS token 检查

`cargo xtask code-shape` 会扫描 `crates/livecell/assets/`（不含 `tokens.css`、`motion.css` 与 `vendor/`）及示例目录中的全部 CSS，命中以下任一字面量写法即报错（实现见 `css_tokens.rs` 与 `css_calc.rs`）：

- 十六进制颜色字面量。
- `height`、`min-height`、`max-height`、`block-size` 中的 `rem` 字面量。
- `margin`、`padding`、`gap`、`inset` 与方位偏移中的非零 `rem` 字面量（须用 `var(--kxed-space-*)` 或 `calc(-1 * var(--kxed-space-*))`）。
- 宽高属性中的非零 `em` 字面量（图标与键帽几何须读 `--kxed-icon-size-*` 或组件 token；`letter-spacing` 与 `text-underline-offset` 除外）。
- 宽度属性或自定义属性中小于 `4rem` 且不在阶梯上的 `rem` 值（小尺寸控件几何须抽为 `tokens.css` 组件 token）。
- `transform`、`translate`、`vertical-align` 中的非零 `rem`/`em`（须读 `--kxed-space-*`、`--kxed-chevron-nudge`、`--kxed-inline-icon-baseline` 等 token；百分比与 `1px` 按压位移除外）。
- `font-size` 中除自定义属性外的任何非零数值（须读 `--kxed-font-size-*` 或 `--kxed-rating-half-size` 等 token）。
- `transition`/`animation` 中的非零 `s`/`ms` 字面量、超出 `0..=9` 的数字 `z-index`，以及新增 `@keyframes`。
- 在 `calc`/`min`/`max`/`clamp` 中将无单位 token（`--kxed-line-height-*`、`--kxed-font-weight-*`、`--kxed-z-*`、`--kxed-motion-scale-*`）与长度值直接加减（长度运算须改读 `--kxed-line-box-*`）。

## 样式与资产

组件样式采用原生 CSS 文件、语义 class 或 `style!`，不依赖原子类 CSS 框架或预处理器；组件所需的 `Style` 与 `Script` 随 `Html` 自动上浮并由 runtime 去重挂载（详见 [资产交付](LIVECELL.md#资产交付)）。

- 按需样式与专属类：`Slider`（`slider.css`）、`Repeater` 与 `KeyValue`（`collection.css`）等低频样式仅在渲染对应字段时下发；`KeyValue` 行操作统一收入 `kxed-key-value-actions` 保持列数对齐，`FileUpload` 删除按钮带 `kxed-file-delete` 呈现危险色。

### 配色与对比度

默认主题在亮色与暗色方案下均满足 WCAG 2.1 AA 对比度标准（由 `browser-regression` 门禁在 Chrome 中使用 axe-core 逐页校验，见[贡献指南的本地门禁](../../../CONTRIBUTING.md#本地门禁)）：

- 文字色与弱化色：`--kxed-<色>-text` 与 `--kxed-<语义>-text` 在亮色白底与 10% 浅底上对比度均 >= 4.6（暗色取 3 或 4 档，其中 danger/red/pink 暗色取 3 档确保 `--kxed-subtle` 悬停对比度 >= 4.5）；`--kxed-muted` 在亮色由 gray-6 与 gray-7 按 40:60 混合，暗色取 dark-1。
- 边框、焦点环与非文本图形（WCAG 1.4.11）：暗色 `--kxed-border` 取 `dark-2`（相对 `--kxed-surface` >= 3.5:1），`--kxed-ring` 取 `blue-4` 并配焦点光晕（>= 5.4:1），`--kxed-disabled` 取 `dark-8` 与 `--kxed-surface` 区分；Tooltip 使用反转语义变量 `--kxed-tooltip-bg` / `--kxed-tooltip-fg`；图表 12 组序列在暗色提亮至 4 档（>= 3:1）。
- 实心底与前景字：primary（blue-8）、success（green-8）、warning（orange-8）、danger（red-8）、info（cyan-9）均配白字（对比度 >= 4.5:1）；命名色中仅 lime、yellow 保留 6 档底色配 gray-9 深色字。
- 代码取色接口：文字 `color` 使用 `Color::text_var()`，SVG 描边、图表序列与开关轨道等图形元素（要求 >= 3:1）使用 `Color::css_var()`。`Color::custom(..).with_var(..)` 可通过 `with_text` 单独指定文字色变量；`css_color` 白名单中的单值 hex 仅宜用于图标图形，状态文字统一使用语义色。
