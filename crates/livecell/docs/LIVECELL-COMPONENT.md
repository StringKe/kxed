# 扩展 SDUI 组件

[Livecell](../README.md)

先做一个带单位的整数输入框，验证服务端校验和错误提示。已有组件时按用途查对应的接口。

| 目标 | 入口 |
| --- | --- |
| 让字段读写表单状态 | [字段](#3-自定义-field) · [属性](#34-控件属性与-wrap) · [校验](#35-校验) · [敏感值](#38-敏感字段) |
| 组合组件 | [布局](#4-自定义-layout) · [详情项](#5-自定义-entry) · [表格列](#6-自定义-column) · [卡片](#7-自定义-widget) |
| 扩展浏览器行为 | [样式](#9-样式) · [事件](#10-浏览器行为) · [JsIsland](#105-客户端岛屿-jsisland-与-registerisland) |
| 验证组件 | [多实例](#12-多实例边界) · [测试](#13-测试) · [常见排错](#15-常见排错) |

完整工程可参考[星级评分字段](../../../examples/livecell-custom-field/README.md)。如果只想响应字段变化，用 [`FormState::on_change`](SDUI-FORMS.md#服务端字段变化回调)。已有动作只需放进行内时，先看[动作列](SDUI-TABLES.md#动作驱动列与行内编辑)。需要新控件标记、属性或交互时，再按下文实现组件。

## 1. 实现时长输入框

新建一个空目录，在其中创建下列三个文件。样式在编译时嵌入。

### 1.1 Cargo.toml

```toml
[package]
name = "duration-field-demo"
version = "0.0.19-alpha"
edition = "2024"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-sdui"] }
```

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
use kxed::plugins::livecell::sdui::schema::field_api::field_builders;
use kxed::plugins::livecell::sdui::{
    Closure, ClosureCtx, ComponentEvent, ElementKind, EventCtx, Field, FieldChrome, IntoClosure,
    LiveComponent, LiveError, LiveResult, RenderCtx, RenderSink, RenderSsr, Schema,
    SchemaComponent, SchemaRender, Section,
};
use kxed::plugins::livecell::style;
use kxed::plugins::livecell::LivecellPlugin;
use kxed::prelude::*;
use kxed::view::view;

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
            unit: Closure::value("分钟".to_string()),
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
    fn render_schema(&self, context: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (mut prepared, text) = self.field.bind(&self.value, context);
        let unit = self.unit.get(&prepared.ctx());
        prepared.set_suffix_if_absent(Closure::value(unit));
        let attrs = prepared.control_attributes();
        let name = prepared.name.clone();
        let control = view! {
            <input
                ..attrs
                id={name.as_str()}
                type="text"
                inputmode="numeric"
                name={name.as_str()}
                value={text.as_str()}
            >
        };
        prepared.wrap(control, FieldChrome::Input, None, sink);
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        view! {
            <section>
                <h1>"Booking"</h1>
                {ctx.render(
                    Section::make("Slot").schema(
                        Schema::new().component(
                            Duration::make("minutes")
                                .label("Duration")
                                .helper_text("整数分钟")
                                .unit("min")
                                .value(self.minutes.clone())
                                .required()
                                .live(),
                        ),
                    ),
                )}
            </section>
        }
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

在工程目录运行服务。

```bash
cargo run
```

打开 `http://127.0.0.1:8080/`。输入 `1.5`，字段下应显示「只接受整数分钟」。改为 `15`，提示应消失，单位仍为 `min`。

示例用 `.live()` 把当前值交给 `Booking::event`，以 `u32` 判断是否能解析。`inputmode="numeric"` 仅提示软键盘类型。这里演示字段反馈，没有保存操作。正式写入时用[服务端校验](SDUI-FORMS.md#服务端校验边界)再次验证必填、数值范围和操作权限。

若 8080 已占用，通过 `KXED__SERVER__HTTP__BIND` 改监听地址。

## 2. 选择扩展接口

独立组件库直接依赖 `kxed-livecell`。复用字段、表格或卡片时开启 `sdui`，导入路径见[包说明](../README.md#分层与-feature)。

| 目标 | 接口 |
| --- | --- |
| 嵌入父模板 | 返回 `impl View`，通过 `{...}` 插入 |
| 作为页面渲染 | 返回 `impl RenderSsr`，用 `ctx.render` 传入表单状态 |
| 实现字段或列 | 将控件写入框架传入的 `RenderSink`。用 `sink.capture(\|s\| s.render(child))` 检查子树，保留当前页的资源与事件 |
| 单独生成 HTML 片段 | 用 `render_with_assets` 保留脚本和样式。只保存 `render_to_string` 的结果会丢失资源 |

## 3. 自定义 Field

### 3.1 三步骨架

| 步骤 | 做法 |
| --- | --- |
| 1. 定义结构体 | 持有一个名为 `field: Field` 的成员（通过唯一入口 `Field::new(name, kind)` 构造，`name` 接受 `impl IntoClosure<String>`），外加组件自身的取值与配置 |
| 2. 实现 `SchemaComponent` | 在 `render_schema` 中依次调用 `Field::bind` 取值、`PreparedField::control_attributes` 生成控件属性、`PreparedField::wrap` 包裹表单外壳 |
| 3. 展开宏 | 在类型底部调用 `field_builders!(你的类型);`，生成全套链式配置方法并自动实现 `AsField` |

### 3.2 Field 通用层持有什么

用 `Field::new` 构造 `#[non_exhaustive]` 的 `Field`。组件只需渲染输入控件。

| 分类 | `Field` 持有的状态 |
| --- | --- |
| 外壳与排版 | `label`、`hidden_label`、`helper_text`、`hint`、`error`、`tooltip`、`placeholder`、`prefix`/`suffix`、`FieldSlots`、`ColumnSpan`、`inline`、`copyable`、`Assets` |
| 交互与可见性 | `required`、`mark_as_required`、`disabled`、`readonly`、`autofocus`、`visible`、live 绑定与 debounce、Alpine 指令、`sensitive` 敏感标记 |
| 校验与取值管线 | 规则列表 `Vec<Rule>`、提交面转换 `Dehydrate`、取值钩子 `after_state_hydrated` 与展示格式化钩子 `format_state` |

### 3.3 取值时序

`Field::bind(&self.value, context)` 返回 `(PreparedField, String)`。按下列次序确定当前值。

| 顺序 | 阶段 | 行为 |
| --- | --- | --- |
| 1 | 求值默认值 | 计算 `.value(...)` 声明的初始值 |
| 2 | 合并 field store | 优先读取路径上的字符串、数字或布尔值。值为数组、对象或路径缺失时取默认值 |
| 3 | 执行 `after_state_hydrated` | 返回值成为本次渲染的正式字段 state，后续同轮闭包与校验规则读到的均是该值 |
| 4 | 执行 `format_state_using` | 仅转换交给 HTML 控件展示的文本，不改变字段 state |

- 布尔控件调用 `Field::bind_bool(&self.flag, context)`。它将 `true`、`"true"`、`"1"`、`"on"` 与 `1` 识别为真，只执行 `after_state_hydrated`。
- 无值的装饰组件调用 `Field::prepare(context)`，只限定路径并关联错误。
- 控件的 `id`、`name` 与 store 键都取 `PreparedField::name`。它已包含 Repeater 或 Modal 的前缀，直接用 `self.field.name` 会丢失前缀。

### 3.4 控件属性与 wrap

`PreparedField` 生成 HTML 控件属性和表单容器。原生不支持 `readonly` 的选择类控件用 `choice_control_attributes` 渲染。

```rust
use kxed::plugins::livecell::sdui::{ChoiceControlKind, PreparedField, View};
use kxed::view::view;

fn plan_card<'a>(prepared: &'a PreparedField<'_>, value: &'a str, selected: &str) -> impl View + 'a {
    let id = format!("{}-{value}", prepared.name);
    let key = format!("plan:{}:{value}", prepared.name);
    let attrs = prepared.choice_control_attributes(ChoiceControlKind::Radio);
    let checked = selected == value;
    view! {
        <label for={id.as_str()} class="acme-plan-card" data-livecell-key={key.as_str()}>
            <input
                ..attrs
                id={id.as_str()}
                type="radio"
                name={prepared.name.as_str()}
                value={value}
                checked={checked}
            >
            {value}
        </label>
    }
}
```

| 方法 / 类型 | 作用 |
| --- | --- |
| `control_attributes()` | 注入槽位与附加 class、HTML 校验约束、`required`/`disabled`/`readonly`/`autofocus`/`placeholder`、无障碍错误关联、live/bind/restore 绑定及 Alpine 属性 |
| `control_attributes_for(target)` | 单字段包含多个子控件且各自绑定不同 store 路径时，将绑定属性改指 `target` |
| `choice_control_attributes(kind)` | 用于 checkbox/radio/select/range/color：只读时输出 `data-kxed-readonly="true"`、不带 `disabled`（除 `Radio`/`Color` 外附带 `aria-readonly="true"`） |
| `choice_control_attributes_for(target, kind)` | 多子控件选择类字段（如权限矩阵）按子路径生成属性 |
| `wrap(control, FieldChrome::Input, extra)` | 套一层承载 `prefix`/`suffix` 的 `kxed-input-wrap`，外包 `kxed-field`、标签、帮助/错误文本、Tooltip、复制按钮并挂载 `Assets`。前后缀画在输入框外框以内的 section 里，最小宽为控件高度减 2px；服务端量不了文字宽度，所以宽度随内容撑开、不截断，调用方不用声明宽度 |
| `wrap(control, FieldChrome::Boolean, extra)` | 标签排在控件右侧，外层附加 `kxed-field-inline` |
| `wrap(control, FieldChrome::Group, extra)` | 原样放入控件不套输入框内层（适用于选项组与富文本容器，需自行决定是否读取 `prefix`） |

- 用 `set_suffix_if_absent` 设置默认尾缀，调用方的 `.suffix()` 优先。用 `is_inline()` 读取选项排列方向。
- 用 `[data-kxed-readonly="true"]` 和 `--kxed-readonly` 定义[只读外观](SDUI-DESIGN.md#交互状态)。
- 选项要在点击时立即反馈，可配合 `$field.select`、`$field.toggle`、`$field.date` 和 [`data-livecell-optimistic`](SDUI-FORMS.md#本地先行的渲染属性)。
- 动态增删的子节点用 `data-livecell-key` 标记。morph 依次按 `data-livecell-key`、`data-livecell-id`、`id` 匹配。同一位置的 `x-data` 换成另一个组件（如 `kxedPicker()` 换成 `{}`）时整节点替换并重新初始化；对象字面量之间与同名组件之间仍原地 morph。

### 3.5 校验

在字段上声明 `Rule`，事件处理时调用 `Validator`。同一条规则提供 HTML 约束、服务端校验和错误文案。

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

在事件处理函数中同时校验自定义字段和内置字段。

<!-- 不编译：handler 里的一句，duration、title、store 与 ctx 来自所在 handler -->
```rust,ignore
use kxed::plugins::livecell::sdui::Validator;

let valid = Validator::new().field(&duration).field(&title).report(&store, ctx);
```

| 入口 | 作用 |
| --- | --- |
| `rule` / `rules` / `mark_as_required[_if]` | `field_builders!` 自动生成的校验配置方法 |
| `validation_attribute` / `validation_message(key, text)` | 自定义报错中的 `:attribute` 名称（优先级：`validation_attribute` > `label` > 字段名），或按规则 key 覆盖错误文案 |
| `Rule::custom` / `Rule::custom_with_key(key, fn)` | 编写自定义校验闭包，可通过 `ctx.get("other_field")` 实现跨字段联动校验 |
| `Validator::report` / `run` / `run_as` / `run_in` | `report` 将错误直接写入 `EventCtx`。`run` 仅返回错误表。`run_as` 传入 viewer 与操作名。`run_in` 在渲染上下文中自检 |

- 空值规则：空值仅触发 `required` 系列、`accepted`、`declined` 与 `custom` 规则，其余格式规则对空值自动放行，因此 `custom` 闭包需自行判断空值。

### 3.6 提交面

`Dehydrator` 根据字段声明过滤并转换提交值。独立数据可以直接调用 `apply`。页面字段依赖 `Viewer`、表单元数据或当前语言时，用 `FormState::submit` 同时完成[校验和转换](SDUI-FORMS.md#服务端校验边界)，保留服务端的求值上下文。

<!-- 不编译：handler 里的一句，duration、slug 与 store 来自所在 handler -->
```rust,ignore
use kxed::plugins::livecell::sdui::{Dehydrator, TextTransform};

let submitted = Dehydrator::new()
    .field(&duration)
    .field(&slug)
    .apply(&store);
```

| 方法 | 作用 |
| --- | --- |
| `trim()` / `strip_characters(chars)` / `transform(...)` | 声明式文本预处理管线，先于自定义转换闭包执行 |
| `dehydrate_state_using(closure)` | 自定义值转换（闭包内 `ctx.state()` 为预处理后文本，`ctx.get(path)` 为 store 原值），返回任意 `serde_json::Value` |
| `saved(cond)` | 控制字段是否保留在提交结果中。默认排除不可见、禁用和只读字段。`.saved(true)` 显式覆盖这三项，写入前仍须核对服务端记录 |

- 局部改写：`Dehydrator::apply` 仅按声明字段原地改写或移除对应路径，表格筛选状态等非表单条目原样保留。

### 3.7 builder 宏清单

从 `kxed::plugins::livecell::sdui::schema::field_api` 选择需要的宏。

| 宏 | 生成的方法 |
| --- | --- |
| `field_builders!(T)` | 含下方全部子宏并实现 `AsField`，另加 `label`、`helper_text`、`hint`、`error`、`required`、`disabled`、`readonly`、`placeholder`、`prefix`/`suffix` 等 |
| `field_class_builders!()` | `class` |
| `field_input_attribute_builders!()` | `extra_input_attribute` |
| `field_live_builders!()` | `live`、`live_with`、`debounce` |
| `field_visibility_builders!()` | `visible` |
| `field_layout_builders!()` | `autofocus`、`hidden`、`tooltip`、`column_span[_sm/_md/_lg]`、`copyable`、`copy_label` |
| `field_slot_builders!()` / `field_slot_builder!(name)` | 八个插槽：`above_label`、`before_label`、`after_label`、`below_label`、`above_content`、`before_content`、`after_content`、`below_content` |
| `field_validation_builders!()` | `rule`、`rules`、`validation_attribute`、`validation_message`、`mark_as_required` |
| `field_state_builders!()` | `format_state_using`、`after_state_hydrated`、`dehydrate_state_using`、`saved`、`trim`、`strip_characters`、`transform` |
| `field_alpine_builders!()` | `alpine` |
| `field_asset_builders!()` | `style`、`script` |
| `field_ui_state_builders!()` | `ui_state`（连接态显隐，位于 `sdui::schema::state_attrs`） |
| `component_asset_builders!(member)` | 为不持有 `Field` 的布局或独立组件生成 `style`、`script` |

- `field_builders!(T)` 还生成 `prefix_html`、`suffix_html`、`inline`、`extra_attribute`、`sensitive` 和 `restorable`。自定义方法应避开这些名称。`value` 由各字段实现。

### 3.8 敏感字段

密码、令牌与一次性验证码用 `.sensitive()` 排除在恢复快照之外。

- `.sensitive()` 从页面的 `data-livecell-store` 快照中排除该路径，并省略控件的 `data-livecell-restore`。非 live 字段保留 `data-livecell-bind`，随表单正常提交。
- 如需恢复默认快照行为，在链式调用末尾追加 `.restorable()` 即可撤销标记。

## 4. 自定义 Layout

布局持有 `SchemaSource`，把 `ClosureCtx` 原样传给子组件。

<!-- 不编译：style!(file:) 在编译期读取应用 crate 里的 assets/callout.css -->
```rust,ignore
use kxed::plugins::livecell::sdui::layouts::layout_span_builders;
use kxed::plugins::livecell::sdui::schema::field_api::component_asset_builders;
use kxed::plugins::livecell::sdui::{
    Assets, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure, IntoSchema,
    RenderSink, RenderSsr, Schema, SchemaComponent, SchemaSource,
};
use kxed::plugins::livecell::style;
use kxed::view::view;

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
    fn render_schema(&self, context: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        if !self.visible.get(context) {
            return;
        }
        sink.merge_assets(&self.assets);
        let style = self.span.style(context);
        let title = self.title.get(context);
        sink.render(view! {
            <div class={CALLOUT.default_classes()} style={style.as_deref()}>
                <h3 class={CALLOUT_TITLE.default_classes()}>{title}</h3>
                {self.schema.view_in(context)}
            </div>
        });
    }
}
```

- `IntoSchema` 支持直接传入 `Schema`、数组、`Vec`、最多 12 元元组或按运行期状态动态构建子树的 `Fn(&ClosureCtx) -> Schema` 闭包。
- 子树要用当前上下文渲染，即 `self.schema.view_in(context)`。另造 `ClosureCtx::empty()` 会让子字段丢失 store、viewer 与校验错误。
- 隐藏组件时直接 `return`，不向 `sink` 写入内容。补丁器会移除节点。
- 多列布局可添加 `GridColumns` 成员与 `layout_columns_builders!(columns)`，将 `GridColumns::declarations(ctx)` 加入 `style`。
- 用 `sink.merge_assets(&self.assets)` 向 `AssetCollector` 写入样式，按哈希去重。

## 5. 自定义 Entry

`InfolistEntry` 以当前记录为求值根，渲染只读详情项。

```rust
use kxed::plugins::livecell::sdui::infolist::entry_builders;
use kxed::plugins::livecell::sdui::{
    ElementKind, Entry, InfolistEntry, PreparedEntry, RenderSink, RenderSsr as _,
};
use kxed::view::view;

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

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let state = prepared.state();
        let Ok(done) = state.parse::<f64>() else {
            prepared.text_or_placeholder(&state, sink);
            return;
        };
        let percent = if self.total > 0.0 {
            done / self.total * 100.0
        } else {
            0.0
        };
        let label = format!("{done} / {}", self.total);
        sink.render(view! {
            <span role="img" aria-label={label.as_str()}>{format!("{percent:.0}%")}</span>
        });
    }
}

entry_builders!(RatioEntry);
```

| 方法 | 语义 |
| --- | --- |
| `value()` / `resolved()` | `value()` 取记录原始值。`resolved()` 在字段缺席或 `null` 时回退到 `.default(...)` |
| `state()` | `resolved()` 转成的展示字符串（可能为空串） |
| `placeholder(sink)` / `text_or_placeholder(text, sink)` | 空串渲染占位符，非空经 `RenderSink` 自动 HTML 转义 |
| `ctx()` / `entry()` | 以整条记录为根的 `ClosureCtx` 与底层 `Entry` 配置 |

- `sdui::infolist` 中的 `entry_builders!(T)` 生成含 `icon`、`color` 的装饰方法。值本身代表图标或颜色时改用 `entry_common_builders!(T)`，避免重名。
- 默认行为：`Entry::new(name, kind)` 的 `kind` 决定 `<dd>` 的 class，未显式设置 `label` 时按字段路径推导（如 `created_at` -> `Created at`）。

## 6. 自定义 Column

自定义列先明确谁拥有点击事件。普通标题列可以承接 `record_url`，动作列、编辑列和快捷筛选列要避免重复跳转。需要在宽表与窄屏卡片保留同一条详情入口时，用 `.record_title()` 指定名称列。隐藏列仅影响显示，服务端按用户权限决定哪些值可以进入记录。

复用内置按钮时，行内动作区传递 `ClosureCtx::at_position(PositionDefault::TABLE_ROW)`。菜单、弹窗内的子控件用 `without_position()` 清除外层默认尺寸。优先级见[位置和变体](SDUI-DESIGN.md#颜色圆角阴影与焦点)。

实现 `TableColumn`，用 `PreparedColumn::decorated` 添加图标、链接与复制按钮。

```rust
use kxed::plugins::livecell::sdui::table::column::column_builders;
use kxed::plugins::livecell::sdui::{
    Column, ElementKind, PreparedColumn, RenderSink, TableColumn,
};
use kxed::view::view;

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

    fn cell(&self, cell: &PreparedColumn<'_>, sink: &mut RenderSink<'_>) {
        if cell.render_empty_link(&cell.state(), sink) {
            return;
        }
        let text = cell.display_text();
        let initials: String = text
            .split_whitespace()
            .filter_map(|word| word.chars().next())
            .collect();
        if initials.is_empty() {
            cell.decorated(text.as_str(), sink);
            return;
        }
        cell.decorated(
            view! { <span role="img" aria-label={text.as_str()}>{initials}</span> },
            sink,
        );
    }
}

column_builders!(InitialsColumn);
```

`PreparedColumn` 与列 builder 宏（位于 `sdui::table::column`）速查：

| 方法 / 宏 | 语义 |
| --- | --- |
| `value()` / `state()` / `number()` | 读取当前行该列原始值（支持 `team.name` 点号下钻）、文本化值或有限浮点数 |
| `text()` / `display_text()` | `text()` 处理空值 placeholder。`display_text()` 叠加词数/字符截断与前后缀 |
| `decorated_text(text)` / `decorated(body)` | 为格式化文本或自定义 HTML 节点统一套用列图标、跳转链接与复制按钮 |
| `render_empty_link(text, sink)` | 本列是标题列且 `text` 为空时，写出占位文字与带名称的链接并返回 `true`，此时 `cell` 直接返回。其他情况返回 `false` |
| `key()` / `ctx()` | 当前行的稳定主键与以整行记录为根的 `ClosureCtx` |
| `column_builders!(T)` / `column_common_builders!(T)` | 全套列配置宏，或去掉 `icon`/`color`/`size`/`weight` 的精简宏（均已含截断与复制宏 `column_text_builders!()`） |
| `column_link_builders!(T)` / `column_edit_builders!(T)` | 链接列（`url`/`open_in_new_tab`）与行内编辑列（`disabled`/`debounce`，需 `edit` 成员）专用宏 |

- 行内可编辑列：通过 `control(kind, events, debounce)`、`field_target()` 与 `field_path()` 对接表单绑定，还要调用 `.without_record_link()`，否则点击输入框会触发整行跳转。
- 列的 `visible` 对整张表求值，逐行条件写入 `cell`。用 `column_style()` 复用内置列样式。

## 7. 自定义 Widget

实现 `Widget`，把标题、页脚、跨列宽度和可见性放在 `WidgetChrome`。

```rust
use kxed::plugins::livecell::sdui::widgets::widget_chrome_builders;
use kxed::plugins::livecell::sdui::{
    ClosureCtx, RenderSink, RenderSsr as _, Widget, WidgetChrome,
};
use kxed::view::view;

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

    fn body(&self, _context: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        sink.render(view! { <p>{self.text.as_str()}</p> });
    }
}

widget_chrome_builders!(NoteWidget);
```

- `widget_chrome_builders!(T)` 要求字段名为 `chrome`，自动生成 `heading`、`description`、`footer`、`column_span` 与 `visible`。
- 在 `mount` 或 `event` 中取数，卡片只负责同步渲染。刷新由页面事件或服务端推送触发。
- 组合方式：放入 `Widgets::make().widget(...)` 容器使用，或手动实现 `SchemaComponent` 转发给 `render_widget(self, ctx)`。

## 8. ElementKind 主题槽位

`ElementKind` 定义组件的默认 CSS 类。输入框用 `input_control` 继承基础样式。

```rust
use kxed::plugins::livecell::sdui::ElementKind;

const ACME_SWATCH: ElementKind = ElementKind::input_control("acme-swatch");
const ACME_SWATCH_GRID: ElementKind = ElementKind::new("acme-swatch-grid");
```

| 构造函数 | 行为 | 适用元素 |
| --- | --- | --- |
| `ElementKind::new(classes)` | 仅输出传入的 class 字符串 | 布局容器、装饰元素、非输入控件、`<td>`、`<dd>` |
| `ElementKind::input_control(classes)` | 在 `Field::new` 与 `PreparedColumn::control` 路径上自动前置 `kxed-input` 基类，复用标准边框、内边距、焦点环与暗色样式 | 用户直接键入或选择的输入控件 |

- 命名隔离：`kxed-` 前缀归框架内置槽位（如 `ElementKind::BUTTON`、`ElementKind::TEXT_INPUT`）保留。第三方组件用自己的 crate 名或产品前缀（如 `acme-`），避免与框架重名。
- 直接调用 `default_classes()` 仅返回自身声明的 class，可通过 `has_input_base()` 判断是否带有输入框基类标记。

## 9. 样式

### 9.1 允许与禁止

组件样式与脚本统一通过编译期宏或远程 URL 声明，渲染期间写入 `RenderSink` 的 `AssetCollector`，自动去重收集并注入页面 `<head>`。

| 维度 | 允许做法 | 禁止做法 |
| --- | --- | --- |
| 样式来源 | `style!(file: "assets/your.css")`（相对本 crate `Cargo.toml`）、外部 `style!(remote: "https://...")`、语义化 class | 内联 `<style>`、任何原子类 CSS 框架（utility CSS framework）、PostCSS |
| 脚本来源 | `script!(file: "assets/your.js")`（默认 `defer` 归入 `Application` 组，此时 `window.$kxed` 已就绪）。`Alpine.data` 归入 `before_alpine` 组并在 `alpine:init` 内注册 | 内联 `<script>`、在 `before_alpine` 脚本顶层直接读取 `window.$kxed` |
| 资产挂载 | 字段调用 `.style(...)`/`.script(...)`，其他组件用 `component_asset_builders!` 或 `sink.merge_assets(&assets)` | 同一页面重复下发相同哈希的静态文件（`AssetCollector` 自动按内容哈希去重） |

- 脚本加载次序详见 [LIVECELL 第 3 节](LIVECELL.md#3-html-与浏览器运行时)。

### 9.2 响应式

服务端仅输出栅格列数与跨列 CSS 变量，具体断点统一由框架 `layout.css` 处理。断点看所在容器的宽度：页面里是 `body`，弹窗与抽屉里是正文区。

| CSS 变量 | 作用 | Rust 生成入口 |
| --- | --- | --- |
| `--kxed-cols`、`--kxed-cols-sm`、`--kxed-cols-md`、`--kxed-cols-lg` | 栅格容器在基础、`48rem`、`62rem`、`75rem` 四档断点下的列数 | `layout_columns_builders!(columns)` + `GridColumns::declarations(ctx)` |
| `--kxed-span`、`--kxed-span-sm`、`--kxed-span-md`、`--kxed-span-lg` | 子项在对应断点下横跨的列数（未设档位自动沿断点链向上继承） | `column_span[_sm/_md/_lg]` 或 `layout_span_builders!(span)` + `ColumnSpan::style(ctx)` |

- 组件沿用公共断点。需要按父容器宽度调整布局时，在容器上声明 `container-name: kxed` 和 `--kxed-query: inline-size`。
- 按内容自适应宽度的父容器可能收缩至零宽。使用 `Widgets` 时可直接查询 `kxed-widgets` 容器。

### 9.3 语义色

`Color` 是支持第三方扩展的开放 newtype，搭配一段 CSS 角色变量即可让自定义品牌色在按钮、徽标、图标与图表中全局生效：

```rust
use kxed::plugins::livecell::sdui::Color;

const BRAND: Color = Color::custom("acme-color-brand").with_var("var(--acme-brand)");
```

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
}
```

- 内置颜色有 `Color::Primary`、`Gray`、`Success`、`Warning`、`Danger` 和 `Info`。还可注册其他颜色，分支判断用 `==`。
- 用 `class()` 返回的语义类名搭配 `.kxed-<role>`，避免按控件和品牌色的组合创建专用类。
- SVG 或内联样式用 `css_var()` 取色。未设 `with_var` 时回退到 `currentcolor`。深浅色用 `light-dark()` 切换。

## 10. 浏览器行为

优先使用 [Alpine CSP 表达式](LIVECELL.md#alpine-csp-子集)、`data-livecell-*` 委托事件与 `$get`、`$set`。需要第三方控件时再注册脚本。

- Alpine 表达式边界：组件入参仅在初始化时读取一次，`x-ref` 归属最近的 `x-data` 根，带点号的全局事件写成 `x-on:kxed:upload-completed.dot.window`。

### 10.1 把自定义事件传给服务端

浏览器 runtime 仅委托监听 9 个原生事件（`click`、`dblclick`、`submit`、`input`、`change`、`focusin`、`focusout`、`keydown`、`keyup`），自定义组件需将私有事件桥接为隐藏 `input` 上的冒泡 `input` 事件：

<!-- 不编译：Swatch 类型按第 3.1 节的形状由应用定义，这里只给 render_schema -->
```rust,ignore
use kxed::plugins::livecell::sdui::{
    ClosureCtx, ElementKind, FieldChrome, RenderSink, SchemaComponent,
};
use kxed::view::view;

const SWATCH_GRID: ElementKind = ElementKind::new("acme-swatch-grid");

impl SchemaComponent for Swatch {
    fn render_schema(&self, context: &ClosureCtx<'_>, sink: &mut RenderSink<'_>) {
        let (prepared, text) = self.field.bind(&self.value, context);
        let attrs = prepared.control_attributes();
        let name = prepared.name.clone();
        let control = view! {
            <div class={SWATCH_GRID.default_classes()} data-acme-swatch="">
                <input
                    ..attrs
                    id={name.as_str()}
                    type="hidden"
                    name={name.as_str()}
                    value={text.as_str()}
                >
                <acme-swatch-picker value={text.as_str()}></acme-swatch-picker>
            </div>
        };
        prepared.wrap(control, FieldChrome::Group, None, sink);
    }
}
```

- `prepared.control_attributes()` 必须挂载在原生的 `input`、`select` 或 `textarea` 上，runtime 的取值、防抖与重挂恢复只识别这三类载体。
- 向表单派发输入事件时开启冒泡，使用 `new Event('input', { bubbles: true })`。组件响应 morph 时触发的内部同步事件应关闭冒泡，避免循环。

### 10.2 用普通脚本注册插件

普通脚本通过 `window.$kxed.use(...)` 注册插件。用 `script!` 把脚本绑定到实际渲染的组件。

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

在 Rust 中关联脚本。页面渲染这个组件时才加载。

<!-- 不编译：应用代码里的一句，field 是已有的字段，脚本文件在应用 crate 的 assets/ 下 -->
```rust,ignore
use kxed::plugins::livecell::script;

let field = field.script(script!(file: "assets/acme-swatch.js"));
```

- 插件名须匹配 `^[a-z][a-z0-9:_-]*$`，同名插件全局只执行一次 `setup`，返回的清理闭包在 `runtime.destroyed` 时自动调用。

### 10.3 可用的扩展点

`setup(kxed)` 接收的对象也可通过 `window.$kxed` 访问。

| 成员 | 用途 |
| --- | --- |
| `send(target, payload?)` / `navigate(url)` | 发送单次组件事件或执行站内导航 |
| `request` | `get`、`query`、`post`、`websocket`、`call`、`update`、`batch`、`upload` 结构化通信方法 |
| `fields` / `theme` | `fields.get(path)` / `set(path, value)` 本地读写 field store。`theme` 控制明暗配色 |
| `hook(name, handler, options?)` | 注册生命周期钩子（`options.priority` 范围 `-100..=100`）。所有 hook 同时向 `window` 派发 `kxed:<name>` 事件 |
| `directive(name, events, handler)` | 注册 `data-livecell-<name>` 委托指令（`name` 匹配 `^[a-z][a-z0-9-]*$`） |
| `registerIsland(kind, driver)` | 为 `JsIsland` 注册客户端岛屿驱动（`mount` / `update` / `unmount`），在 DOM morph 刷新时保活外部 JS 实例，返回注销函数 |
| `effect(kind, handler)` / `use(plugin)` | 处理服务端 `Effect::custom(kind, payload)`（保留 kind 会返回 `ProtocolError::ReservedEffectKind`）。安装插件 |

全部 hook 名称：`message.{enqueued,sent,retrying,failed,completed,received}`、`morph.{updating,updated}`、`page.changed`、`runtime.destroyed`、`theme.changed`、`upload.{started,progress,completed,failed}`。

- `morph.updated` 的 `detail.element` 始终指向更新后的文档内新节点。此外，`window` 上还会派发以下独立状态事件：

| 事件 | 触发时机 | `detail` |
| --- | --- | --- |
| `livecell:error` | 命令失败、序列化失败、morph/资产异常或插件抛错 | `Error` |
| `livecell:command-failed` | `event` 命令超时、断线或收到非收口 HTTP 错误（可 `preventDefault` 接管默认重试通知，见 [LIVECELL 第 7 节](LIVECELL.md#7-页面和状态生命周期)） | `{target, error}` |
| `livecell:validation` | 服务端下发 `validation` effect | 字段路径到错误数组的映射 |
| `livecell:connected` / `livecell:disconnected` | WebSocket 握手完成 / 意外断开（断开至重连期间展示 `[data-livecell-offline]`） | 无 |
| `livecell:offline` | WebSocket 重连退避耗尽，降级为 HTTP-only | `{attempts}` |
| `livecell:restore-truncated` / `livecell:remounted` | 重挂抓取的表单状态超预算截断 / 重挂成功换上新 page | `{paths, store}` / `{restored, truncated, store}` |
| `livecell:unauthorized` | 命令遭 401/403 或连接认证失效，runtime 冻结（可取消，默认整页重载） | 无 |
| `livecell:expired` | page 已回收、重挂预算耗尽或重载后仍被拒（可取消。默认整页重载。页面有未保存或正在填写的表单、原因是 `unauthorized` 或 15 秒内已自动重载过时，改为显示不挡操作的提示条） | `{reason}`（`gone`/`remount`/`unauthorized`） |
| `livecell:optimistic-rollback` | 乐观更新回滚（可 `preventDefault` 接管默认提示） | `{target}`（触发元素或 `null`） |
| `livecell:patch-desynced` | 局部补丁应用失败 | `{target, reason}`（`reason` 为 `missing-target`/`exception`/`rejected`） |
| `kxed:effect` | 收到未注册处理器的自定义 effect | effect 对象 |

### 10.4 Alpine magics

模板可以用下列五个方法在本地联动字段。

| magic | 语义 |
| --- | --- |
| `$get(path)` | 按「已渲染控件 -> `$set` 暂存 -> store 快照」顺序读取裸字段路径（不带 `field:` 前缀），建立 Alpine 响应式依赖；已渲染控件包括打开后移入 body 末端 Portal 的 Modal 与 Drawer 里的控件 |
| `$set(path, value)` | 本地写入 field store 与绑定控件，不立即发请求，随下次动作批次或重挂一并提交 |
| `$when` | 元素自己的 `data-kxed-when` 条件此刻是否成立，由 [`visible_when`](SDUI-FORMS.md#本地联动-visible_when) 输出，应用不用手写 |
| `$theme` | 明暗模式开关：`mode`（档位）、`resolved`（生效值）、`set(mode)`、`toggle()` |
| `$kxed` | 等同 `window.$kxed` |

- 引用边界：快照中未在客户端改过的集合元素存为 `$ref` 引用（见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)），`$get` 遇到引用返回 `undefined`。
- 读后写边界：`$get` 只用于显隐联动。不要读出整组值、拼好新值再写回，连续操作会互相覆盖（见 [LIVECELL 7.2](LIVECELL.md#72-字段值读写合同)）。
- 服务端生成表达式，禁止拼接用户输入。标识符仅允许字母、数字、`-` 和 `_`。
- 路径超限、含空段或含 `__proto__`、`constructor`、`prototype`、`$ref` 时，`get` 返回 `undefined`，`set` 返回 `false`。

### 10.5 客户端岛屿 `JsIsland` 与 `registerIsland`

图表、地图和代码编辑器需要保留自己的 DOM。用 `JsIsland` 声明容器，在浏览器通过 `window.$kxed.registerIsland(kind, driver)` 注册驱动。

- 外层 `.kxed-island` 带稳定键 `island:<id>`、ID、类型、摘要和可选的事件白名单。`<script type="application/json" data-livecell-island-payload>` 保存转义后的数据。
- 内层 `.kxed-island-mount` 标有 `data-livecell-ignore`，页面更新时跳过，保留第三方控件实例。

在组件关联的普通脚本里注册对应 `kind` 的驱动：

```js
const dispose = window.$kxed.registerIsland('echarts', {
  mount(el, payload, ctx) {
    const chart = window.echarts.init(el)
    chart.setOption(payload)
    chart.on('click', (params) => {
      ctx.emit('select_point', { name: params.name, value: params.value })
    })
    return chart
  },
  update(chart, payload, _ctx) {
    chart.setOption(payload)
  },
  unmount(chart, _el) {
    chart.dispose()
  },
})
```

生命周期与安全约定：

| 阶段或成员 | 运行时行为 |
| --- | --- |
| 首屏与动态插入 | DOM 就绪、调用 `registerIsland` 或 `morph.updated` 后自动解析载荷并调用 `mount(el, payload, ctx)`，返回值保存为实例句柄 |
| `morph` 刷新保活 | 比对 `data-livecell-island-hash`：摘要不变则零开销跳过。摘要变化且驱动提供 `update(instance, payload, ctx)` 时原位更新（返回非 `undefined` 则替换实例句柄），未提供 `update` 或 `kind` 切换时先 `unmount` 再重新 `mount` |
| 自动卸载 | 岛屿节点从文档移除（由 `morph.updated` 与 `MutationObserver` 联合感知）、重新注册同名 `kind`、调用返回的 `dispose()` 或触发 `runtime.destroyed` 时保证恰好执行一次 `unmount(instance, el)` |
| `ctx.emit(eventName, detail?)` | 将交互事件以 `{ method: eventName, params: [detail], metadata: { island, kind } }` 发回当前 Livecell 服务端组件。当服务端通过 `JsIsland::on_event` 声明了事件白名单时，未声明的事件名会被客户端直接拒绝 |
| 加载中 | 驱动挂载前，岛屿显示占位 |
| 失败 | 驱动缺失、脚本加载失败、参数解析失败、`mount` 或 `update` 抛错时，运行时卸载实例，在岛屿位置显示本地化的错误提示，并派发 `livecell:error`。页面其他部分不受影响。参数再次变化或重新注册驱动时重新挂载 |
| `ctx.fail(error)` | `mount` 或 `update` 返回之后才发现无法渲染时调用，例如异步加载的库没有到，效果与抛错相同 |

驱动要在脚本执行时同步注册。页面加载完 1 秒后仍没有注册的 `kind` 显示错误，之后注册的驱动会撤掉错误并挂载。

内置图表与热力图的参数类型是 `KxedChartPayload` 与 `KxedHeatmapPayload`，写在 `crates/livecell/web/src/runtime/behavior/contract.ts`。

## 11. 数据与生命周期

在 `mount`、`event`、`info` 或只读的 `query` 中异步取数。`render` 同步执行，只读取已有状态。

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

`MountCtx::reason()` 区分页面挂载的三种来源：

| 取值 | 触发场景 | 副作用规则 |
| --- | --- | --- |
| `MountReason::Initial` | 用户首次打开业务 URL | 允许执行占号、建草稿、发通知或写审计等一次性副作用 |
| `MountReason::Navigate` | 站内导航切入本页 | 按需加载数据，不重复触发首次进入专属副作用 |
| `MountReason::Remount` | 旧节点离线后在新节点恢复页面 | 不要重做一次性写入，否则用户的一次操作会被执行多次 |

- 将数据源直接传给 `TableState::new`。多处复用时用 `SharedRecordSource::new` 或 `record_loader(closure)`。
- `TableQuery::page()` 从 1 开始，`offset()` 从 0 开始。游标分页返回 `RecordPage::with_cursors(previous, next)`。见[表格数据源](SDUI.md#表格)。

## 12. 多实例边界

集群根据页面令牌将请求转给负责节点。网关无需绑定固定后端，节点失效后按[恢复规则](LIVECELL.md#83-状态恢复)重挂页面。

| 维度 | 跨节点与重挂规则 |
| --- | --- |
| Rust 结构体私有字段 | 重挂会执行全新 `mount`，必须跨重挂保留的数据应放入 field store（`Field`）、URL 查询串或外部数据库 |
| Alpine `x-data` 与上传流 | 纯前端 UI 态与在途上传进度重挂后重置，业务状态不要放在 `x-data` 里 |
| 文件上传 `UploadHandler` | 必须写入全集群共享存储（如对象存储或共享卷），写单机本地目录会导致跨节点读取失败 |
| 静态资产与 `local_dir` | `style!(file:)` / `script!(file:)` 在编译期全局注册，任一节点均可按 `<hash>/<path>` 响应（手写 `AssetSource::File` 仅渲染节点可服务）。配置 `livecell.assets.local_dir` 时各节点文件内容必须完全一致 |

## 13. 测试

自定义组件测试只针对公开 API 与输出 HTML/协议消息做断言，不检查内部源码文本或注释。

### 13.1 单元级：直接渲染断言

使用 `Schema::render_to_string(&ClosureCtx::empty())` 可脱离 runtime 直接校验外壳结构、槽位 class、错误态属性（`aria-invalid`、没有 `hidden` 的 `data-livecell-error-for` 错误行）与链式 builder 效果：

<!-- 不编译：测试模块接在 1.3 节 src/main.rs 末尾，引用其中的 Duration -->
```rust,ignore
use kxed::plugins::livecell::sdui::{ClosureCtx, Schema, SchemaComponent, Section};

fn render(component: impl SchemaComponent) -> String {
    Schema::new()
        .component(component)
        .render_to_string(&ClosureCtx::empty())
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

### 13.2 进程级：经 runtime 走一次真实往返

使用 `runtime.test(path, viewer)` 驱动真实 `LiveTest` 会话，可完整验证 field store 覆盖优先级、取值钩子与服务端校验回传（更多驱动方法见 [Livecell 的组件测试驱动](LIVECELL.md#组件测试驱动)）：

<!-- 不编译：测试模块接在 1.3 节 src/main.rs 末尾，引用其中的 Booking -->
```rust,ignore
use kxed::plugins::livecell::sdui::{Effect, LivecellRuntime, ServerMessage, Viewer};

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
    let mut page = runtime.test("/booking", Viewer::anonymous()).await.unwrap();
    page.set("field:minutes", "45").sync().await.unwrap();
    assert!(morph_html(page.response().unwrap()).contains(r#"value="45""#));
}
```

### 13.3 浏览器侧

分别测试直达、站内切入和刷新。框架浏览器测试在 `crates/livecell/web` 下运行 `npm test`，由本包调用 `vp test`。自定义字段可以先对照[评分字段测试](../../../examples/livecell-custom-field/src/tests.rs)，再走完整交互。

| 操作 | 应看到的结果 |
| --- | --- |
| 输入非法值，修正后再提交 | 错误和控件关联，修正后清除，实际提交值与控件一致 |
| 放入 `Repeater` 的两行，再放到弹窗里 | 同名字段值和错误互不覆盖，关闭重开后读到正确记录 |
| 切成只读或隐藏，再修改其他字段 | 旧值不会进入写入对象。服务端明示保留时要单独检查该值来源 |
| 打开同一页面再刷新，或在断线后重挂 | 资源只加载需要的部分，事件不会重复绑定，敏感值不从快照回填 |

## 14. 交付前检查

- 用自有前缀命名样式，保留 `kxed-` 给框架。检查[主题与交互状态](SDUI-DESIGN.md)。
- 外部文本用 `view!` 与 `RenderSink` 转义。使用 `PreEscaped` 时说明由谁清洗输入。
- 自定义事件能更新字段，重挂后只恢复允许的状态。
- 渲染测试覆盖外壳、错误、属性与构造方法。用 `LiveTest` 验证至少一次完整事件。

## 15. 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 自定义组件在 `Repeater` 或弹窗内表单值串位 | 直接读取了未限定的 `self.field.name` 作为控件 `id` / `name` | 统一使用 `Field::bind` 返回的 `prepared.name`（已自动带上外层作用域前缀） |
| 嵌套布局内的子字段丢失了已填值与错误提示 | 在自定义 Layout 的 `render_schema` 中构造了 `ClosureCtx::empty()` | 原样透传外层上下文 `self.schema.view_in(context)` |
| 自定义前端控件改动后服务端收不到更新 | 浏览器 runtime 只监听原生输入载体上的冒泡事件 | 将 `prepared.control_attributes()` 挂在隐藏 `input` 上，并在自定义脚本中派发 `{ bubbles: true }` 的 `input` 事件 |
| 报错找不到样式文件 `assets/xxx.css` | `style!(file: ..)` 在编译期按所属 crate 的 `Cargo.toml` 相对路径读取文件 | 确认 CSS 文件路径相对于当前子包的 `Cargo.toml` 存在且无拼写错误 |
