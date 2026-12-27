# SDUI 表单与动作

[组件索引](SDUI.md) · [字段事件](#字段事件) · [校验与提交](#校验与提交面) · [本地显隐](#本地联动-visible_when) · [本地回填](#用-formeffect-回填和清空字段) · [服务端联动](#服务端字段变化回调) · [确认弹窗](#确认弹窗) · [绑定 Procedure](#绑定-procedure-的表单)

| 想做什么 | 选用的入口 |
| --- | --- |
| 切换时立即显示另一项 | 同页字段用 `visible_when`、`hidden_when`。服务端整组条件用 `Section::visible`，上游字段用 `.live()` |
| 切换站点后按已知映射填入默认值 | `FormEffect::watch` 监听单个源字段，`map_field` 回填一个字段，`fill_fields` 回填多个字段 |
| 清空依赖字段，重新查询 | `FormState::handle_event` 处理字段变化，`is_changed()` 为真时才重算 |
| 弹窗改记录 | `Modal::fill_from_record` 预填，`FormState::scoped(modal_scope(key))` 隔离同名字段 |
| 绑定选项、日期与集合 | 见[选择器](SDUI-FIELDS.md#选择器字段)、[日期](SDUI-FIELDS.md#日期字段)与[多行互斥](SDUI-FIELDS.md#为重复条目限制选项) |
| 提交时拒绝无权或不合法的数据 | 服务端依次检查访问权限、校验可提交字段、生成写入对象。业务服务复核租户和记录范围 |

## Schema 与求值

`Schema` 保存组件声明树。`Closure<T>` 接受常量或 `Fn(&ClosureCtx<'_>) -> T`，每次渲染时求值。

下面的表单包含姓名、席位数、备注、滑块和开关。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn inputs(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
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
| `Schema::new().component(...)` | 收集顶层组件。`Section`、`Fieldset` 与 `Grid` 通过 `.schema(...)` 嵌套组合 |
| `SchemaRender` | `ctx.render(component)` 接收组件，`ctx.render_ref(&component)` 借用组件。两者都返回 `impl RenderSsr`，由当前 `RenderCtx` 提供字段状态、身份和校验结果 |
| `LiveComponent::schema_state()` | 提供当前组件的结构化状态（默认 `Value::Null`），供 `ClosureCtx::get(path)` 按键名、点分路径或数组下标读取 |
| `ClosureCtx` | 渲染期上下文，提供当前字段的 `name()`、`state()`、`validation_error(field)`、`viewer()` 与 `operation()` |
| `RenderOperation` | 区分 `Mount`、`Event` 与脱离 runtime 直接渲染的 `Direct` 阶段 |

`ClosureCtx` 和 `RenderOperation` 让服务端根据当前用户、其他字段的值和渲染阶段决定字段是否显示、是否必填，以及标签、格式和动作参数。

`LiveComponent::render` 可以直接返回 `ctx.render(field)`。并列内容可用元组组合，例如 `(ctx.render(field), ctx.render(button))`。需要 HTML 外壳时，在 `view!` 内嵌入子视图。用 `{ctx.render_ref(&field)}` 借用已构建的字段，可以重复渲染同一份视图。

不依赖页面状态时，普通函数可以返回 `impl View`，模板内直接放入 SDUI 组件。

<!-- 不编译：参考手册片段，需结合完整应用上下文运行 -->
```rust,ignore
use kxed_livecell::sdui::{view, TextInput, View};

fn page() -> impl View {
    view! {
        <section x-data="{open:true}">
            <h1>"Page A"</h1>
            {TextInput::make("name").required().live()}
            <button type="button" data-livecell-click="save">"Save"</button>
        </section>
    }
}
```

### 表单列数

表单默认两列，容器放不下两个 18rem 宽的列时回落一列，下游不用写列数。生效范围是资源新建、编辑与设置表单、`render_form`、动作弹窗与抽屉、`Drawer` 正文及对应的跳转占位，包括其中直接放字段的 `Section`、`Fieldset`、页签面板、向导步骤、折叠面板、`Repeater` 条目与 `Builder` 块。详情、`Infolist`、登录与账户页、筛选栏与筛选抽屉、表格行内编辑和表单外的 `Schema` 不受影响。

非字段子元素（分节、栅格、分组、提示条、操作区）占整行。`Textarea`、`RichText`、`CodeEditor`、`Markdown`、`FileUpload`、`ImageUpload`、`KeyValue`、`Repeater`、`Builder`、`CheckboxList`、`Transfer` 和 `Mentions` 也占整行，其余字段占一格。长说明的 `Placeholder` 按普通字段占一格，需要整行时写 `.column_span_full()`。`Stack` 里的字段保持单列。

| 想改什么 | 写法 |
| --- | --- |
| 整张表单单列或三列 | `Schema::new().columns(1)`，资源表单在 `ResourceContract::form()` 里写。只认表单与弹窗直接渲染的那一层 `Schema`，嵌套 `Schema` 上写了无效。内部分节跟随。三列放不下时降到两列或一列 |
| 单个区块 | `Section::columns(n)`、`columns_md(n)`、`Fieldset::columns(n)` 或 `Grid::make(n)`，列数按声明。里面没写跨列的长内容字段仍占整行 |
| 单个字段占整行 | `.column_span_full()` |
| 长内容字段改回半宽 | `.column_span(1)` |

默认两列里跨列只有一格与整行两种结果：任一档写到 2 及以上等于整行。声明了列数的 `Grid`、分节和字段组里，`column_span(n)` 仍按 n 列计。

### 按钮和动作

用 `Button` 或 `Action` 将参数和元数据分开传入。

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

为 `Action` 添加 `Modal` 可要求二次确认或补充资料。浏览器负责开合，提交时发送同一动作。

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

确认移除用户后，服务端返回通知。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        ctx.render(
            Action::make("remove_user")
                .label("移除用户")
                .color(Color::Danger)
                .modal(Modal::make("移除用户").description("此操作无法撤销。")),
        )
    }
}
```

### 确认弹窗

- **默认标题** `requires_confirmation()` 纯确认框默认取「执行这个操作？」（文案键 `sdui-modal-heading`）。带 `schema`（`modal_schema` 或 `Modal::schema`）的表单弹窗默认取触发按钮文字。显式指定 `modal_heading` 或 `Modal::make` 标题时以指定值为准。
- **字段隔离** Modal 内的表单字段写入 `$modal:<action key>` 命名空间，同名字段互不串值，服务端通过 `modal_field(key, field)` 读取。
- **打开** 关闭的确认弹窗只渲染开合状态的隐藏输入和遮罩外壳。点击后写入 `$ui:modal:<action key> = true` 并立即回传。`$ui:` 只更新界面状态并触发整页重绘，不交给组件 `event`。表格只挂载被点那一行的面板和表单，位置在 `body > [data-kxed-portal]`。`slide_over()` 仍预渲染。
- **等待和恢复** 加载时遮罩阻止重复点击，显示加载圈。回传失败时仍可按 Esc 或点遮罩关闭。重挂时按回传的状态恢复弹窗与允许恢复的未提交输入。没改过表单就关闭时只在浏览器收起，`false` 随下一次动作批次或重挂送达，在那之前重绘仍会带回隐藏的面板，但不会再弹出来；控件值与打开时不同（含已回传的 live 字段）再关闭会立即回传，服务端借此丢掉这次草稿并卸载面板。
- **无障碍与焦点** 面板带 `role="dialog"`、`aria-modal`、`aria-labelledby`、可选 `aria-describedby`、右上角关闭按钮与首尾焦点陷阱。按 Escape、点取消、关闭或遮罩后焦点归还触发按钮。
- **记录预填与提交错误处理** `Modal::fill_from_record()` 打开普通弹窗或 `slide_over()` 时，尚未在 `$modal:<key>` store 中改写的字段自动回落到当前记录值（用户已修改字段以 store 为准）。服务端提交时同样以记录快照垫底未改字段并按弹窗 `Schema` 脱水（非 schema 字段不进提交面）；校验失败或服务端返回 `field_errors` 时写入 `modal_field(key, field)`，弹窗级错误写入 `modal_scope(key)`（渲染 `.kxed-modal-error`），弹窗保持打开并保留用户输入。
- **关闭时机** 提交按钮用 `data-kxed-modal-path` 标记弹窗的开合字段。浏览器收到 `message.completed` 时，`kxedDisclosure` 核对动作名、弹窗路径和校验结果。提交通过后只关闭本次提交的弹窗，同一动作在其他记录上的弹窗保留原来的输入。操作失败或校验不通过时保持打开。自行监听 `kxed:message.completed` 时，可从 `detail.modalPath` 读取提交时的路径。
- **参数输入** `arguments(...)` 接受数组、`Vec<Value>` 或 `|ctx: &ClosureCtx| Vec<Value>` 闭包。`metadata(...)` 接受 `Value` 或闭包（仅非空 JSON 对象时输出）。
- **参数读取** 按钮输出转义后的 `data-livecell-params` 与 `data-livecell-metadata`，服务端以 `ComponentOperation::Call { params, metadata }` 读取，并须将事件参数视为不可信输入校验。

### 权限与外观

`Button`、`ActionIcon`、`Link`、`Action` 和 `ActionGroup` 共用 `ActionChrome`。

- **权限与可用性** `visible` 或 `authorize` 为假时不渲染。用 `disabled` 禁用操作，`keybindings` 绑定快捷键。
- **提示与标识** `label` / `hidden_label`、`icon` / `icon_position`、`tooltip`、`badge` / `badge_color`。
- **外观** 支持 `color`、`variant`、附加属性与静态资产。`size(Size)` 写入 `data-kxed-size`，见[尺寸体系](SDUI.md#尺寸体系)。
- **Alpine 约束** `.alpine(directive, expression)` 与 `extra_attribute` 中的表达式仅限使用 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)。
- **快捷键与徽标**
  - `keybindings` 输出触发按钮上的 `data-livecell-shortcut`（JSON 数组，由 `ActionChrome::shortcut_bindings()` 生成），`.kxed-action` 外壳仅在含 Modal 或快捷键提示时渲染。
  - 只放图标的按钮用 `ActionIcon::make(label, icon)`：默认 `Filled`、主色、md 档，`label` 只写进 `aria-label`，产物是画成 ActionIcon 的 `Button`，其余 builder 与按钮相同。`Action`、`Menu`、`Popconfirm`、`Popover`、`ToggleAction`、`ActionGroup`、`Link` 等触发器写 `hidden_label()` 时画成同一个 ActionIcon；`Button` 没有 `hidden_label()`。ActionIcon 的徽标是右上角 `badge_color` 实心角标。
- **禁用链接** 禁用态 `Link`（`disabled()`、`disabled_if(..)`）或未过 scheme 白名单的 URL 不写 `href` 与 `data-livecell-navigate`，改写 `aria-disabled="true"`、`tabindex="-1"` 与 `data-kxed-disabled`（忙碌态仅写 `aria-disabled`，不触发禁用样式）。
- **动作分组** `ActionGroup` 默认将动作收入 [Menu](SDUI-LAYOUT.md#menu)，`inline()` 改为并排平铺，`overflow(n)` 平铺前 `n` 个可见项并将其余收入「更多」菜单。

预置动作提供标签、颜色和确认提示。持久化由业务代码完成。每组只为主操作调用 `primary()` 或 `color(Color::Primary)`。

| 构造函数 | 按钮外观 |
| --- | --- |
| `EditAction`、`ViewAction`、`ReplicateAction` | 中性的 `Variant::Default` 按钮 |
| `DeleteAction` | 触发按钮是 `Color::Danger` 描边按钮，确认框里的提交按钮才是 danger 实心按钮 |
| `CreateAction` | 主色实心 |

四种常用按钮外观。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
fn buttons(ctx: RenderCtx<'_>) -> impl RenderSsr + '_ {
    ctx.render(
        FusedGroup::make().schema(
            Schema::new()
                .component(Button::make("保存").primary())
                .component(Button::make("预览").outline())
                .component(Button::make("归档").subtle())
                .component(Button::make("删除").color(Color::Danger).outline()),
        ),
    )
}
```

按 `ComponentEvent::target` 处理点击，使用 `Notification` 显示结果。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        ctx.render(Action::make("notify_save").label("保存草稿").primary())
    }
}
```

### 增加自定义字段

`Field::bind` 读取状态，`PreparedField` 生成属性和外壳。自定义控件通过 [field_builders!](LIVECELL-COMPONENT.md#37-builder-宏清单) 复用内置字段方法。

<!-- 不编译：Rating 结构体与 star_option 函数见 examples/livecell-custom-field/src/rating.rs -->
```rust,ignore
const RATING_GROUP: ElementKind = ElementKind::new("demo-rating");
const RATING_STAR: ElementKind = ElementKind::input_control("demo-rating-star");

impl SchemaComponent for Rating {
    fn render_schema(&self, context: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, selected) = self.field.bind(&self.value, context);
        let stars = self.stars;
        let group_class = RATING_GROUP.default_classes();
        let attrs = prepared.choice_control_attributes(ChoiceControlKind::Radio);
        let name = prepared.name.as_str();
        let group = view! {
            <div class={group_class} role="radiogroup">
                @for star in 1..=stars key=star {
                    {star_option(name, &attrs, star, &selected)}
                }
            </div>
        };
        prepared.wrap(group, FieldChrome::Group, None, sink);
    }
}

field_builders!(Rating);
```

完整工程见[星级评分](../../../examples/livecell-custom-field/README.md)。

## 字段事件

`LiveBinding` 控制浏览器何时向服务端同步字段值。同一字段可以同时监听获得焦点、失去焦点和按下回车。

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
        .live_with(LiveBinding::new().on_focus().on_blur().on_enter());
    TextInput::make("email")
        .label(|ctx: &ClosureCtx<'_>| format!("Email ({})", ctx.name()))
        .placeholder(|ctx: &ClosureCtx<'_>| format!("Enter {}", ctx.name()))
        .value(|ctx: &ClosureCtx<'_>| default_for(ctx.name()))
        .required_if(|ctx: &ClosureCtx<'_>| ctx.state().unwrap_or_default().is_empty());
}
```

用 `live()` 在输入防抖结束后发送新值。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        (
            ctx.render(
                TextInput::make("live_query")
                    .label("搜索")
                    .placeholder("在这里输入")
                    .live(),
            ),
            view! { <p>{format!("服务端收到：{}", self.typed)}</p> },
        )
    }
}
```

| 配置方法 | 触发与发送行为 |
| --- | --- |
| 未调用 `live`（默认） | 输入留在浏览器，随下一次动作批次一并提交（见 [非 live 字段随表单提交](LIVECELL.md#6-render-和-morph)）。纯客户端联动用 `$get` / `$set` |
| `.live()` | 监听 `input` 事件，默认带 150 ms 防抖 |
| `.live_with(LiveBinding)` | 自由组合 `input`、`on_change()`、`on_focus()`、`on_blur()` 与 `on_enter()`。不含 `input` 时默认立即发送 |
| `.debounce(Duration)` / `.throttle(Duration)` | 写入 `data-livecell-debounce` 或 `data-livecell-throttle`（整数毫秒）。两者互斥，后设置者生效 |
| `.via(CommandTransport)` | 为这组字段更新选择命令传输方式 |

- **节流策略** `throttle(interval)` 首次触发立即发送，间隔期内保留最后一次输入并在到期时发送，持续打字不会无限推迟更新。
- **输入法与冒泡保护** 中文等输入法组合输入期间不发送中间 `input`，按下候选确认的 Enter 也不触发提交，组合结束后再发送最终文本。事件只读取绑定控件自身，忽略子控件冒泡的输入。
- 防抖、节流、提示延时与通知有效期都使用 `std::time::Duration`。

要在某个事件触发时调用独立动作，见 [Livecell 的原生事件绑定](LIVECELL.md#6-render-和-morph)。

## 校验与提交面

`Rule` 声明输入限制。浏览器可提前提示错误，服务端负责最终判断。`Dehydrator` 根据 `Schema` 导出允许提交的字段。

在空表单中点「注册」，浏览器会先提示错误。填入有效邮箱和至少 8 位密码后，服务端再次校验。示例只统计通过次数。`.password()` 把输入框标为敏感字段，默认不进入恢复快照。自定义的 `self.form` 仍要在每次校验后清掉密码。

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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
            .password()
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
            .filter(|field| matches!(*field, "signup_email" | "signup_password"))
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
        let valid = validator.report(&self.form, ctx);
        self.form["signup_password"] = Value::Null;
        if valid {
            self.saved += 1;
            ctx.notify("success", format!("已注册 {} 次", self.saved));
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        (
            ctx.render(Self::email()),
            ctx.render(Self::password()),
            ctx.render(Action::make("signup_submit").label("注册").primary()),
        )
    }
}
```

可在字段上声明规则。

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

服务端在写库前通过 `Validator` 批量校验并将错误写入 `EventCtx::add_error`（仅需结果不写上下文时调 `run`、`run_as`、`run_in` 或 `is_valid`）。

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
| 校验文案定制 | 占位 `:attribute` 依次取 `validation_attribute`、label、字段名。整条覆盖用 `Rule::message`，按键覆盖用 `Field::validation_message(Rule::key(), ...)` |
| `Rule::regex` | 对齐浏览器 `v` flag 整串匹配子集并编译为线性时间自动机（无环视、反向引用与 `\b`。上限：pattern 512 字符、文本 4096 字符、自动机 256 KiB） |
| `Validator` | `Validator::new().field(&x)` 逐个添加，或 `Validator::from_schema(schema)` 自动收集可见容器内全部字段（支持 `.without("name")` 与 `.schema(...)`，跳过 `visible(false)` 与 `$` 字段） |
| `Dehydrator` | 脱水：`strip_characters` -> `trim` -> `transform` -> `dehydrate_state_using`，这几步只处理字符串，`RichText` 的 HTML 同样经过。水合：`after_state_hydrated` -> `format_state_using` |

- **空值判定** 空值（缺席、`null`、纯空白串、空数组/对象。`false` 与 `0` 非空）仅触发 `required` 家族、`accepted`、`declined` 与 `custom`，其余规则直接放行。
- **集合、复制与条目动作** 集合与选项（`bind_values`）优先取 `FieldView::merge` 合并值（见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)）。`$field.duplicate` 仅复制已渲染子字段。`Repeater::item_actions(actions)` 支持在竖排、`table` 与 `simple` 三种模式下为每个条目渲染自定义行内动作，求值上下文作用域绑定到当前条目（对象数组用 `ctx.get("字段")`、一维数组用 `ctx.get(ctx.scope())` 读取当前条目）。只用 `items` 或 `items_with` 声明固定条目、没有 `schema`、`table`、`simple` 条目模板也没有 `add_action` 的 `Repeater` 不渲染「添加条目」键。
- **无障碍标签** 外壳输出 `<label id="{name}-label" for="{name}">`（自动推导时加 `kxed-sr-only`）。`Select` 面板与 `RichText` 的可编辑元素挂 `aria-labelledby`，`CodeEditor` 高亮层挂 `aria-hidden="true"`。

### 服务端校验边界

`FormState::submit` 在同一次提交中使用两份数据。`current(ctx.fields())` 取可写的普通字段。校验和生成业务值时，框架另外带上服务端保存的 `$` 元数据，例如 `$async_options`。依赖这些数据的可见性与校验条件能和渲染时保持一致。元数据本身不会写进业务对象。校验失败返回 `None`，错误按表单作用域写入 `EventCtx`。

验证条件分组时，先隐藏含必填项的分组并提交，再切到显示状态并留空提交。后一次应显示字段错误。补齐后检查实际写入对象，确认不含 `$async_options`。见[资源表单用例](../src/fly/resource/pages/tests/form.rs)和[异步选项用例](../src/sdui/fields/tests/select.rs)。

- **路径锁定** `disabled`/`disabled_if` 或 `readonly`/`readonly_if` 为真时登记路径锁定，浏览器对该路径及子路径的 `field:` 与 `$field.*` 写入按 `FieldApply::Dropped` 丢弃（组合字段同步隐藏增删改排按钮）。
- **提交面排除** `disabled`、`readonly`（外观见[交互状态](SDUI.md#交互状态)）与 `visible`/`visible_when` 为假（见[本地联动](#本地联动-visible_when)）的字段默认不进提交面（`Field::dehydrated` 返回 `None`）。显式 `.saved(true)` 保留时业务层仍须复核原记录。
- **非锁定开关与直传** `without_key_editing()`、`without_delete_button()` 仅隐藏按钮。`FileUpload::direct()` 须配 `verify_token(uploads.verifier())` 与 `ObjectStoreUploads`（见[直传对象存储](LIVECELL.md#直传对象存储)）。
- **表格与 Modal 隔离** `$table.<表>.selected` 限本页 key（重查标 `selection_stale`，`keep_selection_on_reload` 关闭，`read_query_string` 复位）。Modal 隔离在 `$modal:<key>`（`resolved_key`、`modal_form`）。

### 客户端校验

仅将与服务端判定一致的规则写入 `data-livecell-rules`。浏览器在失焦和提交前检查这些规则。

| 规则名 | 来源 | 参数 | 判定 |
|---|---|---|---|
| `required` | 常量形式的 `required()` 声明与 `Rule::required` | 无 | 取值为空即失败 |
| `min_length`、`max_length` | `Rule::min_length`、`max_length` | 整数 | 文本按 Unicode 码点计，数组按元素数计 |
| `min`、`max` | `min_value`、`max_value`，`between` 展开成这两项并共用一条文案 | 数字 | 取值按十进制浮点解析，解析不出数字也算失败 |
| `pattern` | `Rule::regex`、`alpha`、`alpha_num`、`alpha_dash` | JS RegExp 源码 | 按 `v` flag 编译，整串匹配 |
| `email`、`url`、`numeric`、`integer` | 同名规则 | 无 | 与服务端 `is_email`、`is_url`、`number_of`、`is_integer` 同一定义 |

- **仅服务端判定** `size`、`multiple_of`、`starts_with`/`ends_with`、`in_values`/`not_in`、`confirmed`/`same`/`different`、`accepted`/`declined`、自定义规则、超子集的 `regex` 与条件必填（`required_if*`）不下发浏览器。
- **错误节点** 字段固定渲染 `<p id="{name}-error" class="kxed-error" data-livecell-error-for="{字段路径}" role="alert" hidden>`，非载体触发器挂 `data-livecell-invalid-for` 同步 `aria-invalid`。
- **触发时机** 字段聚焦过再失焦就校验该字段，不要求输入过，Tab 扫过空的必填字段也会报错；用鼠标点别处离开时，等这次点击完成再显示错误；已显示错误的字段在输入时随时重判。带 `data-livecell-validate` 的提交键（`render_form` 自动输出，作用域取 `<form>` 或 `data-livecell-validate-scope`）发送前校验可见字段并聚焦首个报错项，最终结论以服务端为准。收起的折叠和未选中页签里的字段提交前不判，由服务端判定后[展开定位](SDUI-DISPLAY.md#折叠页签与步骤)。

### 本地先行的渲染属性

选择类控件点击时，浏览器在发送请求前当帧先行更新值载体与选中样式，待服务端 morph 回执到达后对齐最终状态（引擎协议见 [LIVECELL.md 7.3](LIVECELL.md)）。内置组件已自动输出以下属性，自定义选择控件可按表接入。

| 属性 | 写在哪里 | 取值与作用 |
|---|---|---|
| `data-livecell-click` 加 `data-livecell-params` | 选项按钮 | `$field.select`、`$field.toggle` 或 `$field.date`（params 为 `[路径, 值]`，`$field.toggle` 可再带一个独占取值数组，选中其中一项清掉其余取值，选中其他项清掉它们），点击当帧写值载体并同步同路径选项的 `aria-*` 与 `data-livecell-selected` |
| `data-livecell-label` | 选项按钮 | 选中后写进显示框的文字。默认取去空白 `textContent`，选项含图标或说明文字时必须显式指定 |
| `data-livecell-selected-label="<字段路径>"` | 显示选中项文字的元素 | `select` 与 `date` 点击后写入被点选项的 label（`input` 写 `value`，其余写 `textContent`），`toggle` 不改 |
| `data-livecell-invalid-for="<字段路径>"` | 不是值载体、但要同步 `aria-invalid` 的元素 | 例如 Select 的 combobox 触发器。客户端校验显示与清除错误时同步 `aria-invalid` |
| `data-livecell-optimistic="false"` | 选项按钮或 `data-livecell-update` 元素 | 跳过本地写值，只发命令，由服务端重画结果 |
| `data-livecell-update` 加 `data-livecell-update-value` | 按钮或表单控件 | 将非对象 JSON 值写进路径的值载体，并按值相等同步同路径元素的 `aria-*` 与 `data-livecell-selected` |
| `data-livecell-validate` | 提交按钮、Wizard 的下一步与完成、Fly 保存按钮 | 发送前校验作用域内可见字段，有错不发命令。作用域由 `data-livecell-validate-scope` 或最近的 `<form>` 界定 |

- **选项与载体** 选项按钮须预渲染 `aria-selected`/`aria-checked`/`aria-pressed` 之一（路径不含 `field:`）。`DateTimePicker` 不写 `data-livecell-selected-label`。隐藏文本框载体须加 `data-kxed-carrier`。
- **跳过本地写值** 切换日历视图、Wizard 跳步或发送 `{"$page": true}` 等意图对象时，应设 `data-livecell-optimistic="false"`。

### 本地联动 visible_when

当字段显隐仅取决于同页其他字段的值时，使用 `visible_when(Condition)` 或 `hidden_when(Condition)` 让浏览器当帧切换显示，省去服务端往返。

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

- **条件构造** `Condition::field(路径)` 支持 `eq(v)`、`ne(v)`、`is_in([..])`、`filled()`、`blank()`、`checked()`、数值比较 `gt(f64)`、`ge(f64)`、`lt(f64)`、`le(f64)` 及布尔组合 `and(..)`、`or(..)`、`not()`（`Repeater` 内写条目相对路径。比较兼容 `"1"` 与 `1` 及 `is_truthy` 真值集）。
- **数值比较** 只认数值与十进制数字字符串，首尾空白忽略；缺席、空串、纯空白、布尔、数组与非数字一律不成立，`lt`、`le` 也一样，不会把空值当 0。`Alert::visible_when(Condition::field("weight").gt(100.0))` 在权重超过 100 时才显示提示，与 `closable()` 同用时两者须同时成立。
- **双端求值** 浏览器挂 `$get('<路径>')` 拼成的 Alpine CSP `x-show`（依赖字段须同页渲染载体）。服务端同步求值控制首屏 `display:none` 并在为假时跳过校验与提交面（与 `visible`/`hidden_if` 同用时须同时满足）。

### 用 FormEffect 回填和清空字段

在同一个 `Schema` 中声明源字段、目标字段和 `FormEffect::watch`。它监听一个字段，值改变后在浏览器里按声明顺序执行动作，不额外占用表单布局。放进 `Repeater` 时用行内字段名，每一行独立联动。

例如，编辑页已经保存了自定义语言、币种和时区。首次打开时保留这些值。用户切换站点后，先清空原来的邀请域名，再用新站点的默认值回填其余字段。

<!-- 不编译：此片段追加到已有站点选择器和四个目标字段的 Schema 中。 -->
```rust,ignore
use kxed_livecell::sdui::FormEffect;
use serde_json::json;
use std::collections::BTreeMap;

let schema = schema.component(
    FormEffect::watch("site")
        .clear("invite_domain")
        .map_field("language", BTreeMap::from([
            ("s1".into(), json!("en")),
            ("s2".into(), json!("pt-BR")),
        ]))
        .fill_fields(BTreeMap::from([
            ("s1".into(), BTreeMap::from([
                ("currency".into(), json!("USD")),
                ("timezone".into(), json!("America/New_York")),
            ])),
            ("s2".into(), BTreeMap::from([
                ("currency".into(), json!("BRL")),
                ("timezone".into(), json!("America/Sao_Paulo")),
            ])),
        ])),
);
```

- 默认初始化只记录当前值。只有源值变化时才执行。需要新建页第一次显示就填入默认值时，在联动声明末尾加 `.run_on_init()`。这会连同 `clear` 一起执行，编辑页原有值也可能被覆盖。
- `map_field` 按源值给一个目标赋值，`fill_fields` 按源值给多个目标赋值。未命中映射时跳过该动作。例如上例清空站点时，邀请域名仍会清空，其他三项会保留。如需一并清空，在映射之前加 `.clear_fields(["language", "currency", "timezone"])`。`clear` 写入空字符串，`set` 写入指定值。
- `map_field_with` 和 `fill_fields_with` 在服务端渲染时根据 `ClosureCtx` 构造映射。映射随页面下发，只放当前用户可见的数据。需要查库或重新判断权限时，使用[服务端字段变化回调](#服务端字段变化回调)，提交时仍须校验字段组合。

若本次渲染不需要联动，用 `visible`、`hidden` 或 `hidden_if` 控制是否输出联动组件。可对照[组件定义](../src/sdui/fields/form_effect.rs)、[浏览器执行顺序](../browser/components/form-effect.ts)和[初载保留旧值的测试](../browser/tests/components-form-effect.test.mjs)。

## 认证表单

认证表单负责字段校验和页面渲染。密码、两步验证和会话由[账户服务](FLY.md#账户与会话)处理。

| 组件 | 用途与关键配置 |
| --- | --- |
| `LoginForm` | 含 `username`、`password`（走敏感 `TextInput::password()`）与 `remember`（对接 `LoginOptions::remember`，见[认证配置](../../plugins/docs/AUTH.md#配置)） |
| `TotpChallengeForm` | 6 位数字验证码表单，带 `inputmode="numeric"`、`autocomplete="one-time-code"` 与 `Rule::regex("[0-9]{6}")` |
| `TotpSetupForm` | 绑定两步验证表单，展示只读可复制且不进提交面的密钥与 otpauth URI、外部传入的 `qr(PreEscaped<String>)` 二维码插槽及带 `Rule::accepted()` 确认框的恢复码列表 |
| `TotpDisableForm` | 关闭两步验证表单，校验当前密码或验证码二选一（错误统一挂在密码字段上） |
| `SimplePage` | 登录等非侧栏页面的居中窄面板外壳（`wide()` 放宽至 44rem）。上述四个表单均提供 `schema()`、`validator()` 与 `submit(Action)` |
| `AccountPage` | 原生账户页：`document(csrf)` 注入令牌。支持 `brand`、`Layout::theme_script()`、`headless()`、`user` 与 `workspace` + `card(label, html)` |
| `AccountForm` / `AccountInput` | 组装原生 POST 表单与字段，`AccountInput` 区分 `new_password`、`current_password`（默认带可访问显隐切换）、`checkbox`、`helper`、`tooltip` 与 `error` |

- **账户卡片里的字段排布** 两个及以上字段的表单与[其他表单](#表单列数)一样默认两列、放不下时一列，标题、说明与提交键占整行。字段数为奇数时首个字段占整行，其余两两成行。只有一个字段时不分列，字段限宽 30rem。API 令牌页的名称与有效期同样两列。登录等单页表单保持单列。
- **账户字段的说明** `AccountInput::tooltip` 把说明收进 label 后的问号，悬停或键盘聚焦时显示，账户卡片里的字段用它。`helper` 一直显示在字段旁，内置的注册页与首次设密页用它提示密码要求。

- **账户页 hook 里的表单卡片** `AccountHook` 槽位的渲染闭包里调用 `AccountForm::render_card_to(key, hook, sink)`，输出与内置账户卡片同标记的 `section.kxed-account-card`，表单原生 POST 到 `AccountForm::new` 给的 action，CSRF 与语言取自 hook 上下文。`key` 在页面内须唯一，用于生成卡片与字段 id；非 `AccountHook` 槽位调用会 panic。

- **运维找回边界** 框架不内置邮件发送通道，不提供邮件重置密码或邮件 MFA。Fly 应用可通过运维命令 `fly user password` 与 `fly totp reset` 重置凭证，详见 [Fly 账户运维命令](FLY.md#账户运维命令)。

## 表单和动作状态

`FormState::scoped(modal_scope(key))` 捕获对应 Modal 字段（写错误渲染 `.kxed-modal-error` 并保留弹窗）。普通表单忽略 `$table`/`$modal`，`Table` 提供 `row_action`/`bulk_action` 与 `row_actions`/`bulk_actions`。

### 服务端字段变化回调

`FormState::watch` 在服务端处理已经收到的字段事件。若只需按已知映射在浏览器里同步改值，用 [FormEffect](#用-formeffect-回填和清空字段)。只有显隐变化时用 [visible_when](#本地联动-visible_when)。

`Select`、`Toggle`、`DateTimePicker`、集合控件和 `.live()` 字段写入前，运行时保存该路径的旧展示值。改变字段值的 `$field.*` 调用也转换成 `field:<path>` 更新。普通表单与指定作用域的弹窗表单均可接收变化。

| 处理步骤 | 接口和约定 |
| --- | --- |
| 注册 | 构造时用 `on_change(field, handler)`、`on_any_change(handler)`，已有实例用 `watch`、`watch_any` 追加。回调随实例释放，复用实例时可用 `clear_watchers()` 解绑 |
| 分派 | 调用 `form.handle_event(&event, ctx)`，未认领返回 `None`。重复选同值也返回 `Some(change)`，但 `change.is_changed()` 为假，不触发回调。普通 `form.apply(&event, ctx.fields())` 只跟踪修改状态 |
| 读取 | `FieldChange::field` 取路径，`previous` 与 `value` 取前后值，字符串可用 `previous_str` 与 `as_str` |
| 修改 | 回调按注册顺序运行。`FormChangeCtx` 可用 `clear`、`clear_fields`、`set` 写入，用 `get`、`current` 查看结果，用 `event` 访问事件上下文。同一消息中的后续操作和渲染能读到新值 |
| 后续工作 | 取得 `change` 后先检查 `is_changed()`，再异步查询并用 `clear_field` 或 `set_field` 改值。装载记录的 `fill` 和恢复快照都不重放旧变化 |
| 兄弟字段与展示状态 | `change.sibling(name)` 取同一层的兄弟路径。写入任一段以 `$` 开头的路径（如 `items.0.$card`）是只读展示状态，渲染闭包能读到，不进提交面，不算未保存 |
| Fly 资源页 | 在 `ResourceContract::form_for(&self, _scope)` 的字段上直接声明 `after_state_updated` / `after_state_updated_async` 与 `depends_on`（见 [`FLY.md`](FLY.md#字段变化后查数据)），由框架在事件阶段调度，且保留无关字段的本地选择能力 |

只需要同步清理时，用 `apply_with` 同时处理表单字段和组件自身的状态。下例中，用户改选游戏才清空场次和搜索结果。

<!-- 不编译：示意自定义 LiveComponent 中使用 FormState 响应 Select.live 变化并清空依赖字段与旧查询结果 -->
```rust,ignore
if self.form.apply_with(&event, ctx, |change, form| {
    if change.field() == "game" {
        form.clear("match_id");
        self.results.clear();
    }
}) {
    return Ok(());
}
```

### 二态切换动作 ToggleAction

`ToggleAction` 根据当前记录状态在开/关两态间切换外观、确认方式与提交值，实现 `SchemaComponent` 且可作为 `ActionTrigger::Toggle` 接入 `ActionSet`。

- **构造与预置**
  - `ToggleAction::make(name, field)`：默认以 `is_truthy(field)` 判断当前状态，开/关提交值默认 `true` / `false`。
  - 预置构造函数自带多语言文案与确认配置：`ToggleAction::enable_disable(name, field)`（停用用 `Color::Warning` 并带 `confirm_turn_off`）、`ToggleAction::publish_unpublish(name, field)` 与 `ToggleAction::pin_unpin(name, field)`。
- **状态与目标字段**
  - `.state_using(|ctx| ...)` / `.checked(bool)`：覆盖默认布尔判断；`.when_value(value)`：按记录字段等于标量/枚举值判断当前处于开启态（与 `state_using` / `checked` 互斥，后设者覆盖）。
  - `.values(on_value, off_value)`：指定开启与关闭时各自写入的目标值。
  - `.value_field(field)`：指定提交给服务端时写入的目标字段名（缺省使用构造时传入的 `field`）。
- **方向性外观、通知与确认**
  - `.turn_on_label(..)` / `.turn_off_label(..)`、`.turn_on_color(..)` / `.turn_off_color(..)`、`.turn_on_icon(..)` / `.turn_off_icon(..)`、`.turn_on_tooltip(..)` / `.turn_off_tooltip(..)`、`.turn_on_success(..)` / `.turn_off_success(..)`。
  - `.confirm_turn_on(title)` / `.confirm_turn_on_description(..)` / `.confirm_turn_on_color(..)`、`.confirm_turn_off(title)` / `.confirm_turn_off_description(..)` / `.confirm_turn_off_color(..)` 与 `.confirm_both(on_title, off_title)`：默认渲染就地 `Popconfirm`（位置由 `.popconfirm_placement(OverlayPlacement)` 控制，默认 `OverlayPlacement::Top`）；调用 `.requires_modal_confirmation()` 改为打开 `Modal` 确认框。
- **绑定执行** `.run(procedure)`（与 `.arguments`/`.metadata` 互斥）绑定 `#[mutation]` procedure，可配合 `.input(..)`、`.success(..)` 与 `.key(..)`。

### 绑定 procedure 的动作

通过 `Action::run(procedure)`、`Popconfirm::run(procedure)` 或 `ToggleAction::run(procedure)`（统一包装为 `ActionTrigger`）可将动作直接绑定到 `#[mutation]` 生成的 procedure，并交由 `ActionSet` 统一管理权限投影、快照复核与调用（启动注册时自动核对名称与类型，见 [LIVECELL 的调用 procedure](LIVECELL.md#调用-procedure)）。

| 阶段 / 方法 | 行为与约束 |
| --- | --- |
| 构造期约束 | `ActionSet` 的 `row`/`bulk`/`page` 注册（`key_field` 默认 `id`）。`.run` 禁混写 `.arguments`/`.metadata`，动态集合在 `procedure_uses()` 返回 `actions.procedure_uses()` |
| 渲染前 `collect` | `table.load()` 或 `list.load()` 后调 `actions.collect(&state, ctx.procedures()).await?`（`TableState` 与 `ListState` 均实现 `ActionRecords` trait），记录本页 `snapshot` 并执行 `admit_many` 过滤，产出 `row_actions()`、`bulk_actions()`、`page_actions()` |
| 事件期 `handle` | `actions.handle(&event, ctx, &state).await?` 重新校验可见性、禁用态与实时 `admit_many` 权限，核对本页快照 key 后按单行 `{<key_field>: key}` 或批量 `{ids: [..]}`（合并 Modal 字段）调用 procedure。对于 `ActionTrigger::Toggle`，服务端无视客户端额外参数，固定按 `snapshot` 记录重算 `next_value` 并写入 `{value_field: next_value}`；对带 `Modal::fill_from_record()` 的弹窗先用快照垫底未改字段再按 `Schema` 脱水 |
| 返回值 `ActionOutcome` | `Done` 与记录已消失的 `Reload` 均需重新 `load` 与 `collect`。`Failed` 已自动将错误写入 `$modal:<key>`（或 `modal_field(key, field)`）或通知。`Ignored` 表示非本组动作事件 |

### 绑定 procedure 的表单

使用 `Schema::bind(create_order)` 后，在 mutation 的输入结构上声明 garde 规则。绑定后再调用字段 `.rule(..)` 会 panic。独立表单仍用 `Rule`。

- **提交与即时校验**
  - `form.call(&schema, ctx).await?` 按 Schema 脱水（可能隐藏项写 `Option<T>`）并调 procedure。
  - `form.apply(&event, ctx.fields())` 认领更新后调 `form.validate(&schema, ctx).await?` 仅校验已触碰字段。
  - `form.is_dirty()` 按值判定：触碰过的字段只要有一个与装载值不同就算未保存，全部改回装载值后标记撤销；缺席、`null`、空串与空数组视为同一个空值。
  - 动态表单由 `schema.procedure_uses()` 登记。
- **远程选项 `Select::remote`** 以 `OptionsInput { search, page, values }` 取 `Collection`，调 `form.options` 响应 `field:<name>:search` 与 `$field.loadMore`，写 `<name>:options`/`_more` 并返 `form.state()`。
- **选择器远程候选** `Transfer`、`Cascader`、`Mentions` 与 `Autocomplete` 均提供同名 `remote(query)` 入口。

`Rule` 映射（`rule_parity.rs`）：`required`/`min_length`/`max_length`/`size` 对 `length`，`min_value`/`max_value`/`between` 对 `range`，`email`/`url` 同名，`regex`/`alpha*` 对 `pattern`，`starts_with`/`ends_with` 对 `prefix`/`suffix`。

| `Rule` | 在 input 上的写法 |
|---|---|
| `numeric`、`integer` | 字段类型写数字或整数，表单字符串转不过去是 rule 为 `type` 的违例 |
| `multiple_of` | `custom` 校验函数 |
| `in_values`、`not_in` | 取值写成 enum，或 `custom` |
| `accepted`、`declined` | 字段类型写 `bool`，`custom` 要求为真或假 |
| `confirmed`、`same` | `matches(<另一字段>)` |
| `different`、`required_if_equals`、`required_unless_equals` | 结构体级 `custom`，读同一 input 的另一字段 |

以下规则的默认行为不同，迁移时请显式指定。

| 差异 | `Rule` | garde |
|---|---|---|
| 不带模式的 `length` | 按字符计 | 按字节计，中文一个字算 3。与 `Rule` 对齐时写 `length(chars, ..)` |
| `pattern` | 整串匹配（HTML `pattern` 语义） | `Regex::is_match`，只要有一段匹配就通过。要整串匹配时自己写 `^` 与 `$` |
| `alphanumeric` | `alpha_num` 只认 ASCII 字母与数字 | 按 Unicode 判定，中文与带重音的字母也通过。只要 ASCII 时用 `pattern(r"^[A-Za-z0-9]+$")` |

此外，`Rule::email` 拒绝无点号域名（如 `a@b`），而 garde 的 `email` 接受。若要求域名必含点号需在 garde 上额外叠加 `pattern`。
