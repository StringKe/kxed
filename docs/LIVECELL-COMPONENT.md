# kxed SDUI 组件编写指南

这份指南面向要给 kxed Server-Driven UI 写自己组件的开发者：自定义字段、布局、只读 entry、表格列、仪表盘卡片，以及配套的 CSS 与浏览器插件。

框架没有组件注册表。扩展点只有三样：公开 trait、公开类型和 builder 宏。自定义组件是普通 Rust 类型，放在自己的 crate 里，不需要改动 `kxed-livecell` 或 `kxed-livecell-sdui`。

本指南说明如何编写组件。字段、表格、动作和布局的行为见 [SDUI 合同](SDUI.md)，生命周期与 wire protocol 见 [Livecell](LIVECELL.md)，Resource 与数据操作见 [Fly](FLY.md)。[livecell-custom-field](../examples/livecell-custom-field/README.md) 提供可运行的自定义字段工程。

遇到不认识的名字查 [术语表的 Livecell、SDUI 与 Fly](GLOSSARY.md#livecellsdui-与-fly)。

本文的导入路径写成 facade 形式。直接依赖 crate 时把 `kxed::plugins::livecell::sdui::` 换成 `kxed_livecell_sdui::`，`kxed::plugins::livecell::` 换成 `kxed_livecell::`，其余不变。

## 1. 起步：一个完整可跑的自定义 Field

`Duration` 是一个带单位后缀的时长输入。它不存在于框架里，全部代码都在应用 crate 内。

### 1.1 Cargo.toml

```toml
[package]
name = "duration-field-demo"
version = "0.1.0"
edition = "2024"

[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", features = ["livecell-sdui"] }
```

kxed 还没有发布到 crates.io，写法与 [README 快速开始](../README.md#快速开始)一致。

### 1.2 assets/duration.css

```css
.app-duration {
  font-variant-numeric: tabular-nums;
  text-align: end;
}
```

### 1.3 src/main.rs

<!-- 不编译：完整工程由 guide-check 按 1.1 到 1.3 节重建后编译，style!(file:) 要读工程里的 assets/duration.css -->
```rust,ignore
use kxed::plugins::livecell::sdui::elements::{HtmlH1, HtmlInput, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::{
    Closure, ClosureCtx, ComponentEvent, ElementKind, EventCtx, Field, FieldChrome, Html,
    IntoClosure, LiveComponent, LiveError, LiveResult, RenderCtx, Schema, SchemaComponent,
    SchemaRender, Section,
};
use kxed::plugins::livecell::style;
use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;

/// 输入控件槽位。`input_control` 让 `Field::new` 先写入 kxed-input 基类，
/// 自定义控件因此与内置 TEXT_INPUT 共用同一套输入外观。
const DURATION_INPUT: ElementKind = ElementKind::input_control("app-duration");

pub struct Duration {
    field: Field,
    value: Closure<String>,
    unit: Closure<String>,
}

impl Duration {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        Self {
            field: Field::new(name, DURATION_INPUT),
            value: Closure::value(String::new()),
            unit: Closure::value("min".to_string()),
        }
        .style(style!(file: "assets/duration.css"))
    }

    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    pub fn unit(mut self, unit: impl IntoClosure<String>) -> Self {
        self.unit = unit.into_closure();
        self
    }
}

impl SchemaComponent for Duration {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (mut prepared, text) = self.field.bind(&self.value, context);
        let unit = self.unit.get(&prepared.ctx());
        prepared.set_suffix_if_absent(Closure::value(Html::text(&unit)));
        let control = HtmlInput::new()
            .with_attributes(prepared.control_attributes())
            .id(&prepared.name)
            .r#type("text")
            .inputmode("numeric")
            .name(&prepared.name)
            .value(&text)
            .to_html();
        prepared.wrap(control, FieldChrome::Input, None)
    }
}

field_builders!(Duration);

#[derive(Default)]
struct Booking {
    minutes: String,
}

impl LiveComponent for Booking {
    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if event.target != "field:minutes" {
            return Err(LiveError::not_found(format!("unknown event {}", event.target)));
        }
        self.minutes = event.payload["value"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !self.minutes.is_empty() && self.minutes.parse::<u32>().is_err() {
            ctx.add_error("minutes", "只接受整数分钟");
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Booking")))
            .child(ctx.render(Section::make("Slot").schema(
                Schema::new().component(
                    Duration::make("minutes")
                        .label("Duration")
                        .helper_text("整数分钟")
                        .unit("min")
                        .value(self.minutes.clone())
                        .required()
                        .live(),
                ),
            )))
            .to_html()
    }
}

#[kxed::main]
async fn main() -> kxed::Result<()> {
    App::new()
        .plugin(LivecellPlugin::new().page("/", Booking::default)?)
        .run()
        .await
}
```

### 1.4 跑起来

```bash
cargo run
```

入口写法与 [上手教程](guide/README.md) 相同，打开的地址是 `http://127.0.0.1:8080/`；要换端口时设 `KXED__SERVER__HTTP__BIND`，配置来源见 [配置参考](CONFIGURATION.md#来源与优先级)。

这个工程没有注册 SecurityPlugin，Livecell 按来源限速时只能取连接对端，本机直连不受影响；配置成集群时启动日志会有一条 `category=security` 的 warn 说明这一点。部署到反向代理之后注册 SecurityPlugin 并设 `security.trusted_proxy.policy`，限速改按它还原的客户端地址计，见 [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出)。

打开 `http://127.0.0.1:8080/`。字段拿到的 label、必填星号、helper 文本、错误提示、无障碍关联、`data-livecell-model` 绑定与 `.class()`、`.disabled()`、`.column_span()` 这类链式 builder，全部来自 `Field` 与 `field_builders!`，没有一行是手写的。

`LiveComponent` 只有 `render` 必须实现，`mount`、`event`、`authorize_query`、`query` 与 `drop_component` 直接写成 `async fn`。`query` 收 `&self`，`async fn` 写法的 future 借用组件，组件因此要是 `Sync`；字段里有 `Cell` 或 `RefCell` 时改写成返回 `impl Future<Output = LiveResult> + Send` 的普通 `fn`，先 clone 出要用的字段，再交给 `async move`。

包住另一个页面的组合组件把内层存成 `ComponentBox::new(page)`，按同名方法转发。`Booking` 写了 `event` 是因为字段带 `.live()`；只渲染的页面不写 `event`，默认实现把收到的事件按未知 target 拒绝，返回 404 `component_not_found`。

## 2. 选层：runtime 还是 schema

`kxed-livecell` <- `kxed-livecell-sdui` 是单向依赖。

| 层 | crate | 拥有 | 不认识 |
| --- | --- | --- | --- |
| runtime | `kxed-livecell` | component lifecycle、类型化 HTML 构建、wire protocol、字段值存储、资产三层解析、browser runtime | 任何字段或布局类型 |
| schema | `kxed-livecell-sdui` | `Schema`、字段、布局、动作、表格、详情、仪表盘、`ElementKind` 主题槽位 | 无 |

`kxed-plugin-livecell` 是把 runtime 接进 kxed 进程 lifecycle、HTTP 面与 WebSocket 面的 host adapter。`kxed-livecell-fly` 是依赖 SDUI 的独立应用层，拥有 Resource 契约与 CRUD 页面。基础组件不依赖这两个上层 crate。

判断你的组件落在哪一层，问三个问题：

1. 它需要 `Field`、`Entry`、`Column`、`WidgetChrome` 或 `Schema` 吗？需要就是 schema 层组件，依赖 `kxed-livecell-sdui`。
2. 它只产出自有 HTML，不复用任何字段外壳吗？那它是 runtime 层组件，只依赖 `kxed-livecell`，实现 `LiveComponent` 或直接返回 `Html`。
3. 它要改 wire protocol、page 生命周期或字段值存储吗？这三样不是扩展点，改动它们意味着改框架本身，不属于第三方组件。

绝大多数第三方组件在 schema 层。依赖 `kxed-livecell-sdui` 就同时拿到 runtime 层的全部公开类型，它整体 re-export 了 runtime。

第三方组件 crate 只依赖 `kxed-livecell-sdui`（或 `kxed-livecell`），不反向依赖 `kxed` facade。

## 3. 自定义 Field

### 3.1 三步骨架

1. 类型持有一个名为 `field` 的 `Field` 成员，加上自己的取值与配置。
2. `impl SchemaComponent`，在 `render_schema` 里用 `Field::bind` 取值、`PreparedField::control_attributes` 装配控件属性、`PreparedField::wrap` 套上外壳。
3. 底部写 `field_builders!(你的类型);`，一次生成全套链式 builder 并实现 `AsField`。

`Field::new(name, kind)` 是唯一的构造入口。`name` 是 `impl IntoClosure<String>`，既能是字面量也能是闭包。

### 3.2 Field 通用层持有什么

`Field` 本身不是字段，它是所有字段共用的 chrome 载体：label、hidden_label、helper_text、hint、error、tooltip、placeholder、prefix、suffix、required、mark_as_required、disabled、readonly、autofocus、visible、inline、live 绑定与 debounce、八个内容槽 `FieldSlots`、四档 `ColumnSpan`、copyable、额外 class 与属性、Alpine 指令、`Assets`、校验规则 `Vec<Rule>`、`Dehydrate` 提交面声明、`format_state` 与 `after_state_hydrated` 两个取值钩子，以及 `sensitive` 标记。

控件本身的 HTML 由你写。外壳、无障碍关联与 wire 属性由 `Field` 与 `PreparedField` 给。

`Field` 是 `#[non_exhaustive]`，只能用 `Field::new` 构造，之后按成员赋值或用 builder 宏修改。

### 3.3 取值时序

`Field::bind(&self.value, context)` 返回 `(PreparedField, String)`。这条路径固定是四步：

1. 求值 `value(...)` 声明的 default。
2. 读 field store：store 里这个字段名下是字符串、数字或布尔时用 store 的值，把 default 丢掉。store 是 morph 之后的真源，default 只在 store 缺席或存的是数组、对象这类非标量时兜底。
3. 跑 `after_state_hydrated`。它的返回值成为本次渲染的字段 state，后续所有闭包与规则读到的都是它。
4. 跑 `format_state_using`。它只影响交给控件的展示文本，不改变 state。

因此：想改变别的闭包看到的值，用 `after_state_hydrated`；只想改显示形态，用 `format_state_using`。两个钩子在 store 命中与用 default 两条路径下都生效。

布尔字段用 `Field::bind_bool(&self.flag, context)`，它把 store 里的 `true`、`"true"`、`"1"`、`"on"` 与数字 `1` 归一成 `bool`。这条路径上没有展示文本，`format_state_using` 没有落点，只有 `after_state_hydrated` 生效。

不读值的组件用 `Field::prepare(context)`，只做名字限定与错误注入。

字段名在 `PreparedField::name` 上，已经按 context 的 scope 前缀限定过。它同时是控件 id、`name` 属性与 store key。repeater 或 modal 作用域下它带前缀，直接用 `self.field.name` 会指错位置。

### 3.4 控件属性与 wrap

`PreparedField::control_attributes()` 一次给出控件该带的全部属性：

- 槽位默认 class 与 `.class()` 追加的 class；
- 规则映射出的 HTML 约束（`minlength`、`max`、`pattern`、`inputmode` 等）；
- `required` 与 `aria-required`、`disabled`、`readonly`（选择类控件的例外见本节下文）、`autofocus`、`placeholder`；
- `aria-invalid` 与指向 error、helper 与 tooltip 说明面板的 `aria-describedby`（字段 tooltip 不写 `title`，由 label 后的问号标记外的 SDUI `Tooltip` 显示）；
- `.live()` 声明的 `data-livecell-model`、`data-livecell-events`、`data-livecell-debounce`；
- 没有 `.live()` 且未 disabled 时的 `data-livecell-bind`，浏览器据此把控件当前值放进下一次动作批次，与恢复开关无关；
- 恢复开关打开且字段未 disabled 时的 `data-livecell-restore`；
- `.alpine()` 与 `.extra_input_attribute()` 写入的内容。

一个字段渲染多个子控件、每个子控件绑不同 store key 时用 `control_attributes_for(target)`，它把 `data-livecell-model`、`data-livecell-bind` 与 `data-livecell-restore` 改指给定路径。

浏览器不认 checkbox、radio、select、range 与 color 控件的 `readonly`，只带 `readonly` 的只读字段在页面上照样能点改，服务端再把写入丢弃。这五种控件改用 `choice_control_attributes(kind)`：字段只读时它输出 `disabled` 加 `data-kxed-readonly="true"`，不出 `readonly`、`data-livecell-bind` 与 `data-livecell-restore`，点击与键盘都改不了值；其余属性与 `control_attributes()` 相同。`kind` 是控件种类 `ChoiceControlKind`，框架按它决定是否再加 `aria-readonly="true"`：

| `ChoiceControlKind` | 控件 | `aria-readonly` |
| --- | --- | --- |
| `Checkbox` | `type="checkbox"`，含多选的选项组 | 带 |
| `Switch` | `role="switch"` 的 checkbox | 带 |
| `Select` | 原生 `<select>` | 带 |
| `Slider` | `type="range"` | 带 |
| `Radio` | `type="radio"`，含单选的选项组 | 不带，ARIA 不允许 |
| `Color` | `type="color"` | 不带，ARIA 不允许 |

每个子控件绑不同 store key 的选择类字段（例如权限矩阵每行一个 checkbox）用 `choice_control_attributes_for(target, kind)`，绑定改指规则与 `control_attributes_for` 相同。内置控件的只读外观见 [SDUI 交互状态](SDUI.md#交互状态)，自定义控件的样式按 `[data-kxed-readonly="true"]` 写，未选中处取 `--kxed-readonly`，不套 `:disabled` 的禁用色。

带图片的 radio 卡片这类自定义选择类字段，每个选项这样装配，选项所在的字段类型按第 3.1 节的形状定义。label 上的 `data-livecell-key` 让选项增减后 morph 仍按取值对齐节点，规则见本节末尾：

```rust
use kxed::plugins::livecell::sdui::elements::{HtmlInput, HtmlLabel, ToHtml};
use kxed::plugins::livecell::sdui::{ChoiceControlKind, Html, PreparedField};

fn plan_card(prepared: &PreparedField<'_>, value: &str, selected: &str) -> Html {
    let id = format!("{}-{value}", prepared.name);
    let mut input = HtmlInput::new()
        .with_attributes(prepared.choice_control_attributes(ChoiceControlKind::Radio))
        .id(&id)
        .r#type("radio")
        .name(&prepared.name)
        .value(value);
    if selected == value {
        input = input.checked();
    }
    HtmlLabel::new()
        .r#for(id)
        .class("acme-plan-card")
        .data("livecell-key", format!("plan:{}:{value}", prepared.name))
        .child(input)
        .child(Html::text(value))
        .to_html()
}
```

`PreparedField::wrap(control, chrome, extra_class)` 是渲染的最后一步。它按 `visible` 决定要不要产出节点，套上 `kxed-field` wrapper、跨列 style、八个内容槽、label、hint、helper、error、tooltip 与复制按钮，并把字段自带的 `Assets` 挂到返回的 `Html` 上。

`FieldChrome` 决定排版形态：

| 取值 | 形态 |
| --- | --- |
| `Input` | 控件外再套一层 `kxed-input-wrap`，承载 prefix 与 suffix |
| `Boolean` | label 排在控件之后，wrapper 带 `kxed-field-inline` |
| `Group` | 控件原样放入，不加输入层；选项组、编辑器容器用它 |

只有 `FieldChrome::Input` 会渲染 prefix 与 suffix。用 `Group` 的字段自己决定要不要读 `prepared.field().prefix`。

组件想给自己挂一个默认尾缀而不覆盖调用方的 `.suffix()`，用 `PreparedField::set_suffix_if_absent`。选项类控件用 `PreparedField::is_inline()` 决定横排还是竖排。

多个子节点要在 morph 之后稳定对齐时，给它们写 `data-livecell-key`。browser runtime 的 morph 按 `data-livecell-key`、`data-livecell-id`、`id` 三者之一取 key。

### 3.5 校验

一条 `Rule` 同时回答三件事：映射成哪些 HTML 约束属性、服务端怎么判定、失败说什么。规则写在字段旁边，两侧结论因此不会分叉。

`field_builders!` 生成的校验 builder：`rule(rule)`、`rules(iter)`、`validation_attribute(name)`、`validation_message(key, text)`、`mark_as_required()`、`mark_as_required_if(cond)`。

自定义字段不需要实现任何校验逻辑，规则由 `Field` 承载。要为字段类型提供语义化的默认规则，就在字段类型的方法里往 `Field` 的 `rules` 推入规则：

<!-- 不编译：给 1.3 节 src/main.rs 里的 Duration 补一个方法 -->
```rust,ignore
use kxed::plugins::livecell::sdui::Rule;

impl Duration {
    /// 把「必须是正整数分钟」做成字段自带的规则，调用方不必每次重写。
    pub fn positive(mut self) -> Self {
        self.field.rules.push(Rule::custom_with_key("duration", |value, _ctx| {
            let text = value.and_then(|value| value.as_str()).unwrap_or_default();
            match text.parse::<u32>() {
                Ok(minutes) if minutes > 0 => Ok(()),
                _ => Err(":attribute 必须是正整数分钟。".to_string()),
            }
        }));
        self
    }
}
```

`Rule::custom_with_key` 的 key 让调用方能用 `validation_message("duration", ...)` 覆盖文案。`Rule::custom` 等价于 key 为 `"custom"`。判定闭包拿到本字段取值与完整 `ClosureCtx`，跨字段校验直接 `ctx.get("other_field")`。

空值只触发 required 家族、`accepted`、`declined` 与 `custom`，其余规则对空值放行。因此可选字段留空不会误报格式错误，而自定义规则必须自己处理空值。

`:attribute` 在最终输出前被替换成字段称呼：`validation_attribute` 优先，其次 label，最后字段名。

handler 侧批量跑规则：

<!-- 不编译：handler 里的一句，duration、title、store 与 ctx 来自所在 handler -->
```rust,ignore
use kxed::plugins::livecell::sdui::Validator;

let valid = Validator::new().field(&duration).field(&title).report(&store, ctx);
```

`Validator::report` 把错误写进 `EventCtx`，与逐条 `add_error` 走同一条回传通道。只想拿错误表用 `run(&store)`，要让规则读到身份用 `run_as(&store, viewer, operation)`，在渲染途中自检用 `run_in(&ctx)`。

`Validator::field` 收 `&impl AsField`，`field_builders!` 已经为你的类型实现了 `AsField`，因此自定义字段与内置字段混在同一个 `Validator` 里。

### 3.6 提交面

field store 是浏览器的写入面，提交面是 handler 该看到的值，两者不是同一份。

`field_state_builders!`（含在 `field_builders!` 里）生成的提交面 builder：`trim()`、`strip_characters(chars)`、`transform(TextTransform::Lowercase)`、`dehydrate_state_using(closure)`、`saved(cond)`。

声明式管线先跑，`dehydrate_state_using` 后跑。闭包里 `ctx.state()` 是管线之后的文本，`ctx.get(path)` 仍是 store 原值，返回类型是 `Value`。

`saved` 缺省跟随 `disabled`：disabled 字段默认不进提交面，因为浏览器一侧可以被改回可编辑，服务端不收才是真正的边界。需要保留时显式写 `.saved(true)`。

<!-- 不编译：handler 里的一句，duration、slug 与 store 来自所在 handler -->
```rust,ignore
use kxed::plugins::livecell::sdui::{Dehydrator, TextTransform};

let submitted = Dehydrator::new()
    .field(&duration)
    .field(&slug)
    .apply(&store);
```

`Dehydrator` 逐字段改写而不是重建 store，因此表格状态这类非字段条目原样保留，被排除的字段整条路径消失。

自定义字段要自定义提交面转换时，在构造函数里写 `self.field.dehydrate.state_using = Some(...)`，或让调用方用 `dehydrate_state_using`。

### 3.7 builder 宏清单

`field_builders!(T)` 要求 `T` 有一个名为 `field` 的 `Field` 成员，一次生成全套 API 并实现 `AsField`。它内部由若干可单独使用的宏组成，自己拼 builder 集合时按需调用。全部宏在 `kxed::plugins::livecell::sdui::schema::field_api` 下。

| 宏 | 生成 |
| --- | --- |
| `field_builders!(T)` | 下面全部，加 `label`、`helper_text`、`hint`、`error`、`required`、`disabled`、`readonly`、`placeholder`、`prefix`、`suffix`、`prefix_html`、`suffix_html`、`inline`、`extra_attribute`、`sensitive`、`restorable` |
| `field_class_builders!()` | `class` |
| `field_input_attribute_builders!()` | `extra_input_attribute` |
| `field_live_builders!()` | `live`、`live_with`、`debounce` |
| `field_visibility_builders!()` | `visible` |
| `field_layout_builders!()` | `autofocus`、`hidden`、`tooltip`、`column_span[_sm/_md/_lg]`、`copyable`、`copy_label` |
| `field_slot_builders!()` | 八个内容槽：`above_label`、`before_label`、`after_label`、`below_label`、`above_content`、`before_content`、`after_content`、`below_content` |
| `field_validation_builders!()` | `rule`、`rules`、`validation_attribute`、`validation_message`、`mark_as_required` |
| `field_state_builders!()` | `format_state_using`、`after_state_hydrated`、`dehydrate_state_using`、`saved`、`trim`、`strip_characters`、`transform` |
| `field_alpine_builders!()` | `alpine` |
| `field_asset_builders!()` | `style`、`script` |
| `field_ui_state_builders!()` | `ui_state`（连接态显隐，在 `kxed::plugins::livecell::sdui::schema::state_attrs` 下） |
| `component_asset_builders!(member)` | 不持有 `Field` 的组件用的 `style`、`script` |

`field_slot_builder!(name)` 生成单个槽位 builder，`field_slot_builders!` 用它批量展开。

`field_builders!` 生成的方法名与你自己的方法在同一个类型上，重名会编译失败。字段自有的映射 API 要避开 `label`、`class`、`style`、`value` 之外的通用名；`value` 是各字段自己定义的，不在宏里。

### 3.8 敏感字段

`.sensitive()` 把字段标记为敏感：值不进 page region 的 store 快照，控件也不带 `data-livecell-restore`。这样重挂时明文不会被写进 DOM 再经脏值回传灌回 field store。非 live 的敏感字段仍带 `data-livecell-bind`，值照常随动作批次提交。密码、令牌与一次性验证码用它。`.restorable()` 撤销标记。

## 4. 自定义 Layout

布局不持有 `Field`，也不取值。它持有一个 `SchemaSource`，在渲染时把子组件铺进自己的容器。

与 Field 的差别：没有 `bind`，没有校验，没有提交面，没有字段外壳；有的是 `IntoSchema` 组合、`ColumnSpan` 跨列与可见性。

<!-- 不编译：style!(file:) 在编译期读取应用 crate 里的 assets/callout.css -->
```rust,ignore
use kxed::plugins::livecell::sdui::elements::{HtmlDiv, HtmlH3, ToHtml};
use kxed::plugins::livecell::sdui::layouts::layout_span_builders;
use kxed::plugins::livecell::sdui::schema::field_api::component_asset_builders;
use kxed::plugins::livecell::sdui::{
    Assets, Closure, ClosureCtx, ColumnSpan, ElementKind, Html, IntoClosure, IntoSchema, Schema,
    SchemaComponent, SchemaSource,
};
use kxed::plugins::livecell::style;

const CALLOUT: ElementKind = ElementKind::new("app-callout");
const CALLOUT_TITLE: ElementKind = ElementKind::new("app-callout-title");

pub struct Callout {
    title: Closure<String>,
    schema: SchemaSource,
    visible: Closure<bool>,
    span: ColumnSpan,
    assets: Assets,
}

impl Callout {
    pub fn make(title: impl IntoClosure<String>) -> Self {
        Self {
            title: title.into_closure(),
            schema: Schema::new().into_schema(),
            visible: Closure::value(true),
            span: ColumnSpan::default(),
            assets: Assets::default().styles([style!(file: "assets/callout.css")]),
        }
    }

    component_asset_builders!(assets);
    layout_span_builders!(span);

    pub fn schema(mut self, schema: impl IntoSchema) -> Self {
        self.schema = schema.into_schema();
        self
    }

    pub fn visible(mut self, visible: impl IntoClosure<bool>) -> Self {
        self.visible = visible.into_closure();
        self
    }
}

impl SchemaComponent for Callout {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        if !self.visible.get(context) {
            return Html::default();
        }
        let mut callout = HtmlDiv::new().class(CALLOUT.default_classes());
        if let Some(style) = self.span.style(context) {
            callout = callout.attr("style", style);
        }
        callout
            .child(
                HtmlH3::new()
                    .class(CALLOUT_TITLE.default_classes())
                    .child(Html::text(&self.title.get(context))),
            )
            .child(self.schema.get(context).render(context))
            .to_html()
            .with_assets(&self.assets)
    }
}
```

要点：

- `schema(impl IntoSchema)` 收 `Schema`、数组、`Vec`、最多 12 元的元组，以及 `Fn(&ClosureCtx) -> Schema` 闭包。闭包形式让子树按运行期状态变化。
- 渲染子树永远是 `self.schema.get(context).render(context)`，把当前 context 原样传下去。自己造 `ClosureCtx::empty()` 会切断 store、身份与校验错误。
- 不可见时返回 `Html::default()`，morph 因此把整块从 DOM 摘掉，而不是留一个空壳。
- 自身要当栅格容器时，加一个 `GridColumns` 成员并用 `layout_columns_builders!(columns)`，把 `GridColumns::declarations(ctx)` 拼进 style 属性。
- 布局的 `Assets` 用 `with_assets` 挂到返回的 `Html` 上；`Assets` 按内容哈希去重，同一页多个实例只发一份 CSS。

## 5. 自定义 Entry

Entry 是只读详情里的一项。它不是字段的只读模式：chrome 是 `<dl>` 语义、label 在值上方，硬套表单外壳会产出错误的 DOM。

与 Field 的差别：不写状态、不发事件、不参与校验与提交面；取值路径相对整条记录而不是 field store，求值根由 `Infolist` 换成记录本身。

实现 `InfolistEntry` 两个方法：`entry()` 交出 chrome，`value(prepared)` 渲染值本身。外壳、装饰、链接、badge、复制按钮由框架组装。

```rust
use kxed::plugins::livecell::sdui::elements::{HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::infolist::entry_builders;
use kxed::plugins::livecell::sdui::{ElementKind, Entry, Html, InfolistEntry, PreparedEntry};

const RATIO_VALUE: ElementKind = ElementKind::new("app-ratio");

pub struct RatioEntry {
    entry: Entry,
    total: f64,
}

impl RatioEntry {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            entry: Entry::new(name, RATIO_VALUE),
            total: 100.0,
        }
    }

    pub fn total(mut self, total: f64) -> Self {
        self.total = total;
        self
    }
}

impl InfolistEntry for RatioEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn value(&self, prepared: &PreparedEntry<'_>) -> Html {
        let state = prepared.state();
        let Ok(done) = state.parse::<f64>() else {
            return prepared.text_or_placeholder(&state);
        };
        let percent = if self.total > 0.0 {
            done / self.total * 100.0
        } else {
            0.0
        };
        HtmlSpan::new()
            .role("img")
            .aria("label", format!("{done} / {}", self.total))
            .child(Html::text(&format!("{percent:.0}%")))
            .to_html()
    }
}

entry_builders!(RatioEntry);
```

`PreparedEntry` 的取值面：

| 方法 | 语义 |
| --- | --- |
| `value()` | 记录里的原始取值，不含 default |
| `resolved()` | 参与渲染的取值，缺席或 `null` 时回落到 `default` |
| `state()` | `resolved()` 的文本化结果，可能是空串 |
| `placeholder()` | 空值占位；没设 placeholder 时返回空 `Html` |
| `text_or_placeholder(text)` | 空串走 placeholder，非空经 `Html::text` 转义 |
| `ctx()` | 以整条记录为求值根的闭包上下文 |
| `entry()` | 本条 entry 的通用层 |

`entry_builders!(T)` 要求成员名为 `entry`，生成全套 builder 含 `icon` 与 `color`。值本身就是图标或颜色的 entry 用 `entry_common_builders!(T)`，它去掉 `icon` 与 `color`，你自己的映射 API 因此不会与通用装饰重名。两个宏都在 `kxed::plugins::livecell::sdui::infolist` 下。

`Entry::new(name, kind)` 的 `kind` 决定值所在 `<dd>` 的 class。没有显式 label 时 label 按路径推导，`created_at` 显示成 `Created at`。

装进 `Infolist::make(record).entry(RatioEntry::make("done"))` 就与内置 entry 混排。

## 6. 自定义 Column

Column 是表格里的一列。它不复用 `Field`：字段 chrome 是纵向表单外壳，而列的 label 属于 `<th>` 且每列只出现一次。

与 Entry 的差别：多了排序键、搜索键、列宽、可切换显隐、汇总与整行点击行为；`visible` 的求值上下文是表级而不是行级，按行决定显示与否要写在单元格内容里。

实现 `TableColumn` 两个方法：`column()` 交出 chrome，`cell(cell)` 渲染单元格内容。内容一律经 `PreparedColumn::decorated` 出，它负责贴图标、包链接、挂复制按钮。

```rust
use kxed::plugins::livecell::sdui::elements::{HtmlSpan, ToHtml};
use kxed::plugins::livecell::sdui::table::column::column_builders;
use kxed::plugins::livecell::sdui::{Column, ElementKind, Html, PreparedColumn, TableColumn};

const INITIALS_CELL: ElementKind = ElementKind::new("app-initials");

pub struct InitialsColumn {
    column: Column,
}

impl InitialsColumn {
    pub fn make(name: impl Into<String>) -> Self {
        Self {
            column: Column::new(name, INITIALS_CELL),
        }
    }
}

impl TableColumn for InitialsColumn {
    fn column(&self) -> &Column {
        &self.column
    }

    fn cell(&self, cell: &PreparedColumn<'_>) -> Html {
        let text = cell.display_text();
        let initials: String = text
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .collect();
        if initials.is_empty() {
            return cell.decorated(Html::text(&text));
        }
        let body = HtmlSpan::new()
            .role("img")
            .aria("label", &text)
            .child(Html::text(&initials))
            .to_html();
        cell.decorated(body)
    }
}

column_builders!(InitialsColumn);
```

`PreparedColumn` 的取值面：

| 方法 | 语义 |
| --- | --- |
| `value()` | 本行本列的原始取值，路径以记录为根，`team.name` 直接下钻 |
| `state()` | 取值的文本化结果，可能是空串 |
| `number()` | 数值化结果，非有限数视为缺席 |
| `text()` | 空值回落到列 placeholder 的展示文本 |
| `display_text()` | `text()` 再经词数与字符数截断、前后缀装饰 |
| `decorated_text(text)` | 对已格式化的文本套同一套装饰 |
| `decorated(body)` | 单元格内容的统一出口 |
| `key()` | 本行的稳定身份 |
| `ctx()` | 以整条记录为求值根的闭包上下文 |

可编辑列另外用 `control(kind, events, debounce)` 拿控件属性，`field_target()` 拿 wire target，`field_path()` 拿 store 路径。可编辑列要写 `.without_record_link()`，否则控件被套进链接里，点一下先跳走。

五个宏在 `kxed::plugins::livecell::sdui::table::column` 下：

- `column_builders!(T)`：全套，含 `icon`、`color`、`size`、`weight`；
- `column_common_builders!(T)`：去掉上面四个，取值本身就是图标、颜色或尺寸的列用它；
- `column_link_builders!(T)`：`url` 与 `open_in_new_tab`，可编辑列不要用；
- `column_edit_builders!(T)`：可编辑列的 `disabled` 与 `debounce`，要求成员名为 `edit`；
- `column_text_builders!()`：截断、前后缀与复制按钮，已含在前两个里。

列自带装饰样式时带上 `column_style()`。它是函数不是宏，因为 `style!` 的 include 基准是调用宏的 crate，宏展开到别处会找不到文件。

装进 `Table::make(&state).column(InitialsColumn::make("name").sortable())` 就与内置列混排。

## 7. 自定义 Widget

仪表盘卡片最简单：持有一个 `WidgetChrome`，实现 `Widget` 的 `chrome()` 与 `body(context)`。卡片外壳（标题、描述、页脚、跨列、可见性）由框架组装。

```rust
use kxed::plugins::livecell::sdui::elements::{HtmlP, ToHtml};
use kxed::plugins::livecell::sdui::widgets::widget_chrome_builders;
use kxed::plugins::livecell::sdui::{ClosureCtx, Html, Widget, WidgetChrome};

pub struct NoteWidget {
    chrome: WidgetChrome,
    text: String,
}

impl NoteWidget {
    pub fn make(text: impl Into<String>) -> Self {
        Self {
            chrome: WidgetChrome::new(),
            text: text.into(),
        }
    }
}

impl Widget for NoteWidget {
    fn chrome(&self) -> &WidgetChrome {
        &self.chrome
    }

    fn body(&self, _context: &ClosureCtx<'_>) -> Html {
        HtmlP::new().child(Html::text(&self.text)).to_html()
    }
}

widget_chrome_builders!(NoteWidget);
```

`widget_chrome_builders!(T)` 要求成员名为 `chrome`，生成 `heading`、`description`、`footer`、`column_span`、`visible`。

widget 不取数、不轮询、不发事件。数值由调用方在 `mount` 或 `event` 里取好后传进来，刷新走用户动作或 realtime 推送。

Widget 不自动实现 `SchemaComponent`。放进 `Widgets::make().widget(NoteWidget::make("..."))` 使用，或自己写 `impl SchemaComponent { fn render_schema(&self, ctx) { render_widget(self, ctx) } }`。

## 8. ElementKind 主题槽位

`ElementKind` 是渲染位点对应的一串默认 CSS class，不是字段类型，也不参与任何分派。框架里没有槽位注册表，因此第三方声明槽位不需要框架知情。

两个构造函数：

| 构造 | 行为 | 用于 |
| --- | --- | --- |
| `ElementKind::new(classes)` | 只写入给定 class | 容器、装饰、非输入控件、`<td>`、`<dd>` |
| `ElementKind::input_control(classes)` | `Field::new` 先写入 `ElementKind::INPUT`（`kxed-input`）再写入给定 class | 输入控件 |

`input_control` 只在 `Field::new` 与 `PreparedColumn::control` 这两条路径上叠加基类。直接调 `default_classes()` 拿到的永远是槽位自身的 class，不含基类。`has_input_base()` 读这个标记。

选择哪一个的判据：这个元素是不是用户直接键入或选择的控件？是就用 `input_control`，它让你的控件白拿与内置 `TEXT_INPUT` 相同的边框、内边距、焦点环与深色模式表现，主题只需为你的新 class 补差异样式。容器、包裹层、装饰用 `new`。

避免冲突的规则只有一条：class 串加自己的前缀，不要用 `kxed-` 开头。

```rust
use kxed::plugins::livecell::sdui::ElementKind;

const ACME_SWATCH: ElementKind = ElementKind::input_control("acme-swatch");
const ACME_SWATCH_GRID: ElementKind = ElementKind::new("acme-swatch-grid");
```

`kxed-` 是框架内置槽位的命名空间，它随框架版本增长。用自己的 crate 名或产品名做前缀，你的槽位与官方槽位、以及其他第三方组件的槽位就永远不会撞。

内置槽位是 `impl ElementKind` 上的关联常量（`ElementKind::FIELD`、`ElementKind::LABEL`、`ElementKind::TEXT_INPUT`、`ElementKind::TABLE_CELL` 等）。需要复用官方外观时直接引用它们，例如把自己的按钮放进 `ElementKind::BUTTON`。

## 9. 样式

### 9.1 允许与禁止

样式只用三种形式：

1. 普通 CSS 文件：`style!(file: "assets/your.css")`，路径相对你自己 crate 的 `Cargo.toml` 目录；一次性的样式同样写成文件；
2. 语义 class：一个 class 表达一个语义，样式写在 CSS 文件里；
3. 外部样式表：`style!(remote: "https://...")`。

`style!` 与 `script!` 只有 `file:` 与 `remote:` 两种形式，页面不输出内联 `<style>` 与内联脚本。

禁止 Tailwind CSS、任何 utility CSS framework 和 PostCSS。不要为每个视觉取值造一个 class。

资产随 `Html` 上浮：字段用 `.style(...)`（`field_asset_builders!`），布局与其他组件用 `component_asset_builders!` 生成的 `.style(...)`，或直接 `Html::with_assets(&assets)`。`Assets` 按内容哈希去重，同一页多个实例只发一份。

需要 JS 时用 `script!(file: "assets/your.js")`，默认 `defer`，顺序组是 `Application`。它排在 Alpine CSP 构建之后，此时 `alpine:init` 已经触发，脚本执行时 `window.$kxed` 已经存在。要注册 `Alpine.data` 组件的脚本放进 before_alpine 组，顶层不能读 `window.$kxed`，在 `document.addEventListener('alpine:init', () => Alpine.data('acmeX', (args) => ({...})))` 里注册；加载顺序见 [LIVECELL 第 3 节](LIVECELL.md#3-html-与浏览器运行时)。

### 9.2 响应式

服务端只写自定义属性，断点在 `layout.css` 里，组件不必知道自己被放进多宽的位置。

| 属性 | 含义 |
| --- | --- |
| `--kxed-cols`、`--kxed-cols-sm`、`--kxed-cols-md`、`--kxed-cols-lg` | 栅格容器的列数 |
| `--kxed-span`、`--kxed-span-sm`、`--kxed-span-md`、`--kxed-span-lg` | 栅格项跨的列数 |

三档断点是 30rem、48rem、64rem，由 `@media (min-width: ...)` 与 `@container kxed (min-width: ...)` 同时消费。缺省的档由 CSS 沿断点链向上一档取值，Rust 侧不做回填，只声明需要变化的那一档即可。

不要在组件 CSS 里另立断点。要让子树按容器宽度响应，把容器接进 `container-name: kxed` 并写 `--kxed-query: inline-size`；默认值是 `normal`，因为 `container-type` 连带 layout containment，会让子树里 `position: fixed` 的模态框改以容器为包含块。

Rust 侧的写法：字段用 `column_span[_sm|_md|_lg]`（`field_layout_builders!`），布局用 `layout_span_builders!(span)` 与 `layout_columns_builders!(columns)`。取值分别经 `ColumnSpan::style(ctx)` 与 `GridColumns::declarations(ctx)` 变成声明串。

### 9.3 语义色

`Color` 是私有字段的 newtype，不是 enum。`class()` 产出写进 HTML 的语义 class，`css_var()` 是必须直接取色时（SVG 呈现属性、inline style）用的 CSS 值。

内置语义色是关联常量：`Color::Primary`、`Color::Gray`、`Color::Success`、`Color::Warning`、`Color::Danger`、`Color::Info`。表达式位置照常写 `Color::Primary`。

取值集合对第三方开放，`Color::custom` 随时能造出新值，因此按 `Color` 写穷尽 `match` 是写不出来的。需要分支时用 `==` 比较，或者直接把 `Color` 存进结构体在渲染时求值。

自定义语义色：

```rust
use kxed::plugins::livecell::sdui::Color;

const BRAND: Color = Color::custom("acme-color-brand").with_var("var(--acme-brand)");
```

配套 CSS 补一条变量块，你的语义色就进入 button、badge、icon、stat、chart 全部角色：

```css
:root {
  --acme-brand: #6d28d9;
  --acme-brand: light-dark(#6d28d9, #a78bfa);
  --acme-brand-fg: #f5f3ff;
  --acme-brand-fg: light-dark(#f5f3ff, #150b26);
}

.acme-color-brand {
  --kxed-role: var(--acme-brand);
  --kxed-role-bg: var(--acme-brand);
  --kxed-role-fg: var(--acme-brand-fg);
  --kxed-role-border: var(--acme-brand);
  --kxed-role-soft: color-mix(in srgb, var(--acme-brand) 14%, transparent);
}
```

角色外观写成 `.kxed-<role>.kxed-color-<name>` 这样的组合选择器，因此角色与语义色是两个正交维度，不要写 `kxed-button-brand` 这类耦合 class。

深色模式由 `<html>` 上的 `data-kxed-theme` 切换 `color-scheme`，`light-dark()` 整页换档。不要为深色模式写第二套 class。

`Color::custom` 不带 `with_var` 时，直接取色的场合退回 `currentcolor`。

## 10. 浏览器行为

服务端渲染覆盖不了的交互才写 JS。写之前先确认四件事都做不到：Alpine 指令（`.alpine("x-show", "...")`，表达式限于 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)）、runtime 内置的 `Alpine.data` 组件与 `data-livecell-*` 委托属性、`$get`/`$set` 联动、一次 wire 往返。组件参数只在初始化时读一次，`x-ref` 登记在最近的 `x-data` 根上，runtime 派发的带点事件名在模板里写成 `x-on:kxed:upload-completed.dot.window`。

### 10.1 事件桥接是必答题

browser runtime 的 model 与动作绑定只由 `document` 上委托的九个原生事件触发：`click`、`dblclick`、`submit`、`input`、`change`、`focusin`、`focusout`、`keydown`、`keyup`，与 `on(DomEvent, EventAction)` 支持的事件一一对应（`focusin`、`focusout` 对应 focus、blur）。`compositionstart`、`compositionend` 只用于输入法合成判定，不触发动作。

自定义控件派发的自定义事件（例如富文本控件的 `trix-change`、自研 web component 的 `acme:change`）到不了 model handler。桥接办法是让绑定了 `data-livecell-model` 的那个 `input`、`select` 或 `textarea` 自己冒泡一个 `input` 事件，此刻值已经写进它的 `value`。

桥接不能写成 Alpine 表达式：`new Event(...)` 与 `dispatchEvent` 的多步写法都不在 Alpine CSP 子集内（见 [LIVECELL 第 3 节](LIVECELL.md#alpine-csp-子集)），所以由 10.2 的插件脚本在 document 上监听自定义事件完成。Rust 侧只渲染外壳、hidden input 与自定义元素。`Swatch` 的形状与第 3.1 节一样：一个名为 `field` 的 `Field` 成员，加一个 `value: Closure<String>`。

<!-- 不编译：Swatch 类型按第 3.1 节的形状由应用定义，这里只给 render_schema -->
```rust,ignore
use kxed::plugins::livecell::sdui::elements::{HtmlDiv, HtmlElement, HtmlInput, ToHtml};
use kxed::plugins::livecell::sdui::{ClosureCtx, ElementKind, FieldChrome, Html, SchemaComponent};

const SWATCH_GRID: ElementKind = ElementKind::new("acme-swatch-grid");

impl SchemaComponent for Swatch {
    fn render_schema(&self, context: &ClosureCtx<'_>) -> Html {
        let (prepared, text) = self.field.bind(&self.value, context);
        let control = HtmlDiv::new()
            .class(SWATCH_GRID.default_classes())
            .data("acme-swatch", "")
            .child(
                HtmlInput::new()
                    .with_attributes(prepared.control_attributes())
                    .id(&prepared.name)
                    .r#type("hidden")
                    .name(&prepared.name)
                    .value(&text),
            )
            .child(HtmlElement::new("acme-swatch-picker").attr("value", &text))
            .to_html();
        prepared.wrap(control, FieldChrome::Group, None)
    }
}
```

wire 属性只挂在 hidden input 上：runtime 的取值、防抖与表单态恢复只认 `input`、`select`、`textarea` 三种元素。

派发的 `input` 事件必须 `bubbles: true`，document 上的监听才收得到。反过来，你自己在响应 morph 时派发的事件不要冒泡，否则会与 model 监听互相触发成环。

### 10.2 用普通脚本注册插件

browser runtime 不发布类型声明，也不发布 npm 包。产物只有 `plugins/livecell/engine/assets/runtime.js` 与它的 source map。第三方用普通脚本在 `window.$kxed` 上注册插件。

应用 assets 目录下的 `acme-swatch.js`：

```js
window.$kxed.use({
  name: 'acme-swatch',
  setup(kxed) {
    // 自定义元素派发 acme:change，桥接成绑定控件上的冒泡 input 事件。
    const bridge = (event) => {
      const target = event.target
      if (!(target instanceof Element)) return
      const host = target.closest('[data-acme-swatch]')
      if (!host) return
      const input = host.querySelector('input[data-livecell-model], input[data-livecell-bind]')
      if (!input) return
      input.value = String(event.detail && event.detail.value)
      input.dispatchEvent(new Event('input', { bubbles: true }))
    }
    document.addEventListener('acme:change', bridge)

    // morph 之后重新初始化自定义元素；morph 会把子树换成服务端刚发来的那一份。
    const remount = kxed.hook('morph.updated', () => {
      for (const host of document.querySelectorAll('[data-acme-swatch]')) host.acmeInit?.()
    })

    // 服务端 Effect::custom("acme.flash", payload) 到达时执行。
    const flash = kxed.effect('acme.flash', (effect) => {
      document.dispatchEvent(new CustomEvent('acme:flash', { detail: effect.payload }))
    })

    return () => {
      document.removeEventListener('acme:change', bridge)
      remount()
      flash()
    }
  },
})
```

在 Rust 侧把它挂到字段或组件上：

<!-- 不编译：应用代码里的一句，field 是已有的字段，脚本文件在应用 crate 的 assets/ 下 -->
```rust,ignore
use kxed::plugins::livecell::script;

let field = field.script(script!(file: "assets/acme-swatch.js"));
```

插件名必须匹配 `^[a-z][a-z0-9:_-]*$`，同名插件只会安装一次，重复 `use` 返回已安装的 dispose 函数。`setup` 返回的清理函数在 `runtime.destroyed` 时调用。

页面没用到你的字段就一个字节都不下载，脚本也不进 `runtime.js` bundle。

### 10.3 可用的扩展点

`window.$kxed`（也是 `setup(kxed)` 收到的对象）：

| 成员 | 用途 |
| --- | --- |
| `send(target, payload?)` | 发一次组件事件 |
| `navigate(url)` | 站内导航 |
| `request` | `get`、`query`、`post`、`websocket`、`call`、`update`、`batch`、`upload` |
| `fields` | `get(path)` 与 `set(path, value)`，读写 field store 不发请求 |
| `theme` | 深色模式控制面 |
| `hook(name, handler, options?)` | 注册 lifecycle 钩子，`options.priority` 取值夹在 -100 到 100 |
| `directive(name, events, handler)` | 注册 `data-livecell-<name>` 指令，`events` 是要监听的原生事件名数组 |
| `effect(kind, handler)` | 注册自定义 effect 处理器 |
| `use(plugin)` | 安装插件 |

hook 名：`message.enqueued`、`message.sent`、`message.retrying`、`message.failed`、`message.completed`、`message.received`、`morph.updating`、`morph.updated`、`page.changed`、`runtime.destroyed`、`theme.changed`、`upload.started`、`upload.progress`、`upload.completed`、`upload.failed`。

`morph.updated` 的 `detail.element` 是 morph 之后文档里的目标根：换页时新旧根的 key 不同，Morph 换掉整个元素，`element` 是新根而不是已脱离文档的旧节点。

每个 hook 同时以 `kxed:<name>` CustomEvent 在 `window` 上广播，因此不注册插件也能用 `window.addEventListener('kxed:morph.updated', ...)` 监听。

下列 window 事件不走 hook，这是除 `kxed:<name>` 之外的完整集合：

| 事件 | 触发时机 | `detail` |
|---|---|---|
| `livecell:error` | 命令失败、payload 无法序列化、morph 或资产失败、任何扩展点抛异常 | `Error` |
| `livecell:command-failed` | `event` 命令超时、断线或得到不触发收口的 HTTP 错误，服务端没有给出结论；可取消，未取消时显示内置的重试通知，见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期) | `{target, error}` |
| `livecell:validation` | 服务端返回 `validation` effect | 字段路径到错误文案数组的映射 |
| `livecell:connected` | WebSocket 握手完成 | 无 |
| `livecell:disconnected` | WebSocket 意外断开，随后进入重连退避；`[data-livecell-offline]` 从这里显示到下一次 `livecell:connected` | 无 |
| `livecell:realtime-lagged` | 推送可能丢失：服务端投递通道落后，或 WebSocket 断开后重连握手完成（断开期间的推送不补发） | `{}` |
| `livecell:offline` | WebSocket 退避耗尽，降级为 HTTP-only | `{attempts}` |
| `livecell:restore-truncated` | 重挂抓取的表单态超出预算 | `{paths, store}` |
| `livecell:remounted` | 重挂成功并换上新 page | `{restored, truncated, store}` |
| `livecell:unauthorized` | 命令被 401/403 拒绝或 WebSocket 回执认证已失效，runtime 已冻结；可取消，未取消时整页重载 | 无 |
| `livecell:expired` | page 已回收、重挂预算耗尽或重载后仍被拒，页面需要刷新；可取消，未取消时显示内置重新加载提示 | `{reason}`，取 `gone`、`remount`、`unauthorized` |
| `kxed:effect` | 自定义 effect 没有注册处理器 | effect 对象 |

`directive(name, events, handler)` 里 `name` 必须匹配 `^[a-z][a-z0-9-]*$`。runtime 按 `[data-livecell-<name>]` 向上找元素，把该属性的值当表达式字符串交给 handler。

服务端要触发自定义 effect 用 `Effect::custom(kind, payload)`。`morph`、`redirect`、`navigate`、`validation`、`event`、`remount` 是保留 kind，传进去会返回 `ProtocolError::ReservedEffectKind`。没有注册处理器的 effect 落到上表的 `kxed:effect` window 事件上。

### 10.4 Alpine magics

| magic | 语义 |
| --- | --- |
| `$get(path)` | 读 field store，不发请求 |
| `$set(path, value)` | 写 field store 与绑定控件，不发请求；值随下一次动作批次或重挂回传 |
| `$theme` | 深色模式控制面：`mode` 是档位，`resolved` 是生效配色，`set(mode)` 与 `toggle()` 改档位并写 localStorage |
| `$kxed` | 与 `window.$kxed` 同一个对象 |

`$get` 与 `$set` 的 path 是裸字段路径，不带 `field:` 前缀。`$set('minutes', '30')` 对应服务端 store 里的 `minutes`。

读序是「已渲染控件 -> `$set` 暂存 -> 服务端 store 快照」。快照只有客户端写过的值，数组里来自组件 state 的对象条目只是 `{"$ref": {"key": 身份}}` 或 `{"$ref": {"fp": 指纹}}` 引用（见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)），`$get` 读到仍含引用的值时返回 `undefined`，读组件 state 的值要渲染成控件。`$get` 只用于界面联动，不能拿它的结果拼出新值再写回，读后写的规则见 [LIVECELL 7.2](LIVECELL.md#72-字段值读写合同)。`$get` 建立了 Alpine 响应式依赖，因此 `x-show="$get('kind') === 'a'"` 会随值变化重算。

`$get` 与 `$set` 的表达式字符串必须由服务端 Rust 生成且不拼接用户输入。拼接等于把 XSS 送进 Alpine 求值器。要把不可控文本放进 Alpine 表达式时先规整成只含字母、数字、`-` 与 `_` 的标识符。

空段、`__proto__`、`constructor`、`prototype`、`$ref` 段与超出结构上限的路径一律被拒绝：`get` 返回 `undefined`，`set` 返回 `false` 且不写任何一侧。

## 11. 数据与生命周期

`render` 是同步的。异步取数只能在 `mount` 与 `event` 里做，导航可见树、表格记录与详情数据都要预先算好再交给渲染。组件里出现 `.await` 的地方只有这两处。

组件树不直接执行 SQL。业务写操作在 handler 里经应用 service 完成，组件只描述 UI。

表格取数的唯一入口是 `RecordSource`：

<!-- 不编译：UserRepository 是应用自己的仓储类型 -->
```rust,ignore
use kxed::plugins::livecell::sdui::{
    Record, RecordError, RecordPage, RecordSource, TableQuery,
};

pub struct UserRecords {
    repository: std::sync::Arc<UserRepository>,
}

impl RecordSource for UserRecords {
    async fn load(&self, query: &TableQuery) -> Result<RecordPage, RecordError> {
        let rows = self
            .repository
            .page(query.search(), query.offset(), query.per_page())
            .await
            .map_err(|error| RecordError::new(error.to_string()))?;
        let total = self
            .repository
            .count(query.search())
            .await
            .map_err(|error| RecordError::new(error.to_string()))?;
        let records = rows
            .into_iter()
            .enumerate()
            .map(|(index, row)| Record::keyed(row, "id", index))
            .collect::<Vec<_>>();
        Ok(RecordPage::new(records).with_total(total))
    }
}
```

这个 trait 只有「按查询取一页记录」这一个语义，没有查询构造器、关系与迁移概念。SQL、HTTP、缓存与内存集合都能实现它，实现方写 `async fn`。`TableState::new` 直接收实现了它的值；要交给多处或从 `ResourceContract::records` 返回时用 `SharedRecordSource::new(source)` 包成可 clone 的 `SharedRecordSource`。手里已有异步查询函数时用 `record_loader(closure)` 直接得到 `SharedRecordSource`，不必写 impl。

`TableQuery` 交出搜索词、逐列搜索、排序、分组、筛选、列可见性、`page()`、`per_page()` 与 `offset()`。分页是 1-based 页码加 0-based offset，两者在 `TableQuery` 内部换算。总数未知的游标式数据源用 `RecordPage::with_more(true)` 代替 `with_total`。

汇总值与分组边界必须随记录一起返回（`with_summaries`、`with_groups`），渲染时不再计算。

`MountCtx::reason()` 区分三种 mount：

| 取值 | 含义 |
| --- | --- |
| `MountReason::Initial` | 业务首次进入 |
| `MountReason::Navigate` | 站内导航到本页 |
| `MountReason::Remount` | owner 进程消失后在新节点重挂 |

占号、写草稿、发通知、写审计这类一次性副作用只在 `Initial` 下做。`Navigate` 与 `Remount` 下重做等于把一次用户操作变成多次。

## 12. 多进程边界

page 状态保存在持有该 page 的进程内存里，框架不跨进程复制或搬运。N>1 部署不需要 sticky session：page token 编码 owner 的 pinned tag，接入节点把 HTTP 消息、WebSocket 帧与上传票据透明代理给 owner。owner 退出后浏览器带 store 快照与 DOM 脏值在新节点重挂。

写组件时因此要守住四条：

1. 组件的 Rust 私有内存字段在重挂后不恢复。任何必须活过重挂的状态，要么放进 field store（走 `Field` 与 `.live()`），要么放进 URL（表格状态就是这么做的），要么放进外部存储。
2. Alpine 局部状态与进行中的上传在重挂后不恢复。不要把业务真源放进 `x-data`。
3. `UploadHandler` 必须写全集群可读的共享存储。写本机磁盘的实现在 N>1 下会让下一次请求在另一个节点上读不到文件。
4. `livecell.assets.local_dir` 指向的本地覆盖目录内容必须全集群一致。各节点算出的 hash 不同会让浏览器拿旧节点给的 URL 去新节点请求，结果是 404。

资产交付还有一条与组件直接相关的规则：`style!(file:)` 与 `script!(file:)` 在链接期登记进编译期资产表，渲染期才出现的这类资产在所有节点上都能按 `<hash>/<public path>` 取到，不必在页面组件的 `styles()` 里重复声明。手工构造的 `AssetSource::File` 不在编译期表里，只有渲染它的节点能服务。

## 13. 测试

只通过公开 API 与渲染结果证明合同。不要断言源码文本、注释或函数拼写。

### 13.1 单元级：直接渲染断言

`Schema::render(&ClosureCtx::empty())` 不需要 runtime，适合断言 chrome、class、属性与无障碍关联。

<!-- 不编译：测试模块接在 1.3 节 src/main.rs 末尾，引用其中的 Duration -->
```rust,ignore
use kxed::plugins::livecell::sdui::{ClosureCtx, Schema, SchemaComponent, Section};

fn render(component: impl SchemaComponent) -> String {
    Schema::new()
        .component(component)
        .render(&ClosureCtx::empty())
        .into_string()
}

#[test]
fn custom_field_gets_framework_chrome() {
    let html = render(
        Duration::make("slot")
            .label("Duration")
            .helper_text("整数分钟")
            .required(),
    );
    assert!(html.contains(r#"<div class="kxed-field""#), "{html}");
    assert!(html.contains(r#"class="kxed-label""#), "{html}");
    assert!(
        html.contains(r#"<span class="kxed-required" aria-hidden="true">"#),
        "{html}"
    );
    assert!(
        html.contains(r#"id="slot-helper" class="kxed-helper""#),
        "{html}"
    );
    assert!(html.contains(r#"aria-required="true""#), "{html}");
}

#[test]
fn custom_slot_inherits_the_input_base_class() {
    let html = render(Duration::make("slot"));
    assert!(html.contains(r#"class="kxed-input app-duration""#), "{html}");
}

#[test]
fn custom_field_composes_into_layouts() {
    let html = render(Section::make("Slot").schema(
        Schema::new().component(Duration::make("slot")),
    ));
    let body = html
        .split(r#"class="kxed-section-body""#)
        .nth(1)
        .unwrap_or_default();
    assert!(body.contains(r#"class="kxed-input app-duration""#), "{html}");
}
```

至少覆盖四件事：框架 chrome 到位、槽位 class 正确、错误态渲染（`.error("...")` 之后有 `kxed-field-invalid` 与 `data-livecell-error`）、生成的 builder 真的作用到控件上（`.class()`、`.live()`、`.disabled()`）。

### 13.2 进程级：经 runtime 走一次真实往返

要断言 store 取值、`after_state_hydrated`、`format_state_using` 与校验错误回传，就得有真实的 field store。`ClosureCtx::for_render` 是 crate 私有的，外部只能经 runtime 拿到它。

<!-- 不编译：测试模块接在 1.3 节 src/main.rs 末尾，引用其中的 Booking -->
```rust,ignore
use kxed::plugins::livecell::sdui::{
    ClientKind, ClientMessage, ComponentUpdate, Effect, LivecellRuntime, MountedPage,
    ServerMessage, Viewer, PROTOCOL_VERSION,
};
use kxed::serde_json::{json, Value};

fn patch(mounted: &MountedPage, revision: u64, path: &str, value: Value) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: mounted.guard.clone(),
        csrf: mounted.csrf.clone(),
        revision,
        event_id: "e1".to_string(),
        kind: ClientKind::Event,
        target: path.to_string(),
        payload: json!({ "value": value }),
        updates: vec![ComponentUpdate {
            path: path.to_string(),
            value,
        }],
        calls: Vec::new(),
    }
}

fn morph_html(message: &ServerMessage) -> &str {
    message
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

#[kxed::tokio::test]
async fn store_value_wins_over_the_authored_default() {
    let runtime = LivecellRuntime::default();
    runtime.page("/booking", Booking::default).unwrap();
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/booking", None, viewer.clone()).await.unwrap();

    let response = runtime
        .handle(patch(&mounted, 0, "field:minutes", json!("45")), &viewer)
        .await
        .unwrap();
    assert!(morph_html(&response).contains(r#"value="45""#));
}
```

`runtime.mount(path, query, viewer)` 返回 `MountedPage`，`mounted.html` 是首屏 HTML。消息的 `guard` 回显 `mounted.guard`，含义见 [客户端消息](LIVECELL.md)。`runtime.handle(message, &viewer)` 返回 `ServerMessage`，morph 效果里是重渲染后的 HTML。校验错误在 `Effect::Validation` 里，也在渲染出的 `data-livecell-error` 节点上。

### 13.3 浏览器侧

自定义组件的 JS 属于你自己的 crate，用你自己的测试工具。仓库内 browser runtime 的测试在 `plugins/livecell/engine` 下用 `vp test` 跑，那是框架自己的产物合同，不是第三方扩展点。

## 14. 交付前检查

- 组件 crate 只依赖 `kxed-livecell-sdui` 或 `kxed-livecell`，不反向依赖 `kxed` facade。
- 每个 `.rs` 文件不超过 350 物理行，连续注释块不超过 3 行；超限按真实职责拆 module，不做编号分片。
- 槽位 class 与语义色 class 带自己的前缀，不用 `kxed-` 开头。
- 没有 Tailwind、utility CSS framework 与 PostCSS，没有按列宽折行的 CSS 或 Rust。
- `render` 里没有 `.await`，也没有 SQL。
- 自定义事件都桥接成了冒泡的 `input` 事件。
- 需要活过重挂的状态在 field store、URL 或外部存储里，不在组件私有内存或 `x-data` 里。
- 渲染任何来自用户或数据库的文本都经 `Html::text`；用 `Html::dangerously_from_raw` 的地方在文档里写明调用方必须自己清洗。
- 测试覆盖 chrome、槽位 class、错误态、生成的 builder，以及至少一次经 runtime 的真实往返。
