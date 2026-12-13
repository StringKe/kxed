# 自定义组件

本指南说明如何为 kxed Server-Driven UI 编写自定义字段（Field）、布局（Layout）、详情项（Entry）、表格列（Column）、仪表盘卡片（Widget），以及配套的 CSS 与浏览器扩展脚本。

把样式和脚本声明放在实际输出控件的渲染分支。嵌套组件优先共用外层 `RenderSink`。需要先生成片段时，用 `render_with_assets` 保存 HTML 和资源，再把两者一起交给外层。仅保存 `render_to_string` 的返回值会丢掉子组件声明的脚本。验收时先在新标签页直达组件，再从不含该组件的页面切入，核对提交值和刷新后的结果。

框架不设全局组件注册表，仅通过公开 trait、公开类型与 builder 宏扩展：自定义组件就是应用或独立 crate 中的普通 Rust 类型，无需修改 `kxed-livecell` 运行时或 `sdui` 组件库源码。

- 契约文档：内置组件行为见 [SDUI 合同](SDUI.md)，生命周期与协议见 [Livecell](LIVECELL.md)，后台资源见 [Fly](FLY.md)。
- 术语与示例：名词见 [术语表的 Livecell、SDUI 与 Fly](../../../docs/GLOSSARY.md#livecellsdui-与-fly)，独立工程见 [livecell-custom-field](../../../examples/livecell-custom-field/README.md)。
- 完整可运行自定义字段工程见 [livecell-custom-field 示例](../../../examples/livecell-custom-field/README.md)。
- 导入路径：本文默认使用 facade 路径；直接依赖底层 crate 时，将 `kxed::plugins::livecell::sdui::` 替换为 `kxed_livecell::sdui::`、将 `kxed::plugins::livecell::` 替换为 `kxed_livecell::` 即可。

```mermaid
flowchart LR
    ssr["1. 服务端同步 render()<br/>SchemaComponent -> 安全 Html + Assets"] --> dom["2. 浏览器渲染与本地联动<br/>$get / $set / 客户端 Rule 校验"]
    dom -->|"冒泡 input / click"| evt["3. 服务端异步 event()<br/>Validator + Dehydrator 更新状态"]
    evt --> morph["4. 再次 render() 下发 Effect::Morph<br/>浏览器局部比对更新 DOM"]
```

## 1. 起步：一个完整可跑的自定义 Field

下面在应用 crate 内从零实现一个带单位后缀的时长输入框 `Duration`，涵盖依赖配置、样式文件与页面挂载。

### 1.1 Cargo.toml

```toml
[package]
name = "duration-field-demo"
version = "0.0.19-alpha"
edition = "2024"

[dependencies]
kxed = { version = "0.0.19-alpha", features = ["livecell-sdui"] }
```

依赖安装写法与 [README 快速开始](../../../README.md#快速开始)一致。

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
    Lazy, LiveComponent, LiveError, LiveResult, RenderCtx, RenderSink, RenderSsr as _, Schema,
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

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        view! {
            <section>
                <h1>"Booking"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(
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
                        sink,
                    );
                })}
            </section>
        }
        .render_to(sink);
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

启动应用并在浏览器打开 `http://127.0.0.1:8080/` 即可交互，下方在线示例直接运行同一个 `Duration` 组件（输入非整数将触发服务端校验错误）：

```bash
cargo run
```

<!-- 不编译：省略了 use 导入与外层页面上下文的用法示例 -->
```rust,ignore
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
        if event.target != "field:booking_minutes" {
            return Err(LiveError::not_found(format!(
                "unknown event {}",
                event.target
            )));
        }
        self.minutes = event.payload["value"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        if !self.minutes.is_empty() && self.minutes.parse::<u32>().is_err() {
            ctx.add_error("booking_minutes", "只能填整数分钟");
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        ctx.render(
            Section::make("时段").schema(
                Schema::new().component(
                    Duration::make("booking_minutes")
                        .label("时长")
                        .helper_text("整数分钟")
                        .unit("分钟")
                        .value(self.minutes.clone())
                        .required()
                        .live(),
                ),
            ),
            sink,
        );
    }
}
```

- 监听端口：可通过 `KXED__SERVER__HTTP__BIND` 修改（见 [上手教程](../../../docs/guide/README.md) 与 [配置参考](../../../docs/CONFIGURATION.md#来源与优先级)）。
- 代理限速：部署在反向代理后应注册 `SecurityPlugin` 并设 `security.trusted_proxy.policy`，按真实客户端 IP 限速（见 [LIVECELL 第 8.2 节](LIVECELL.md#82-跨节点透明代理与集群扇出)）。
- 自动获得的能力：标签、必填星号、帮助文本、错误提示、无障碍关联、`data-livecell-model` 绑定以及 `.class()`、`.disabled()`、`.column_span()` 等链式方法全部由 `Field` 与 `field_builders!` 提供。
- 生命周期方法：`LiveComponent` 仅 `render` 必填，其余直接写 `async fn`（无交互页面省略 `event` 时默认回 404 `component_not_found`）；嵌套包装页面可用 `ComponentBox::new(page)` 转发同名方法。
- `query` 与 `Sync`：`query` 借用 `&self` 要求组件满足 `Sync`；含 `Cell`/`RefCell` 时改用普通 `fn` 先 clone 数据再返回 `async move` future。

## 2. 选层：runtime 还是 schema

自定义组件根据是否复用表单、表格或仪表盘外壳，选择仅依赖 `kxed-livecell` 默认引擎或加开 `sdui` 特性（单向依赖 `engine <- sdui`）。

| 层 | 依赖与特性 | 负责内容 | 适用场景 |
| --- | --- | --- | --- |
| runtime | `kxed-livecell`（默认） | 组件生命周期、类型化 HTML 构建、wire protocol、field store、资产解析、浏览器运行时 | 仅输出独立 HTML、不复用任何字段或表格外壳的底层组件 |
| schema | `kxed-livecell`（`features = ["sdui"]`） | `Schema`、Field、Entry、Column、Widget、Action、`ElementKind` 主题槽位（并整体重导出 runtime） | 绝大多数第三方组件：需要复用字段外壳、表格列、详情项或 `Schema` 组合 |

- 第三方组件库只依赖 `kxed-livecell`（按需开启 `sdui` 特性），不依赖上层的 `kxed-plugins`、`fly` 后台层或 `kxed` facade。
- wire protocol、page 生命周期与 field store 属于运行时内部机制，不对组件开放修改。

## 3. 自定义 Field

### 3.1 三步骨架

编写自定义表单字段只需固定三步：

| 步骤 | 做法 |
| --- | --- |
| 1. 定义结构体 | 持有一个名为 `field: Field` 的成员（通过唯一入口 `Field::new(name, kind)` 构造，`name` 接受 `impl IntoClosure<String>`），外加组件自身的取值与配置 |
| 2. 实现 `SchemaComponent` | 在 `render_schema` 中依次调用 `Field::bind` 取值、`PreparedField::control_attributes` 生成控件属性、`PreparedField::wrap` 包裹表单外壳 |
| 3. 展开宏 | 在类型底部调用 `field_builders!(你的类型);`，生成全套链式配置方法并自动实现 `AsField` |

### 3.2 Field 通用层持有什么

`Field` 是所有表单字段共用的外壳与管线载体（标记为 `#[non_exhaustive]`，仅通过 `Field::new` 构造），自定义组件只需编写核心输入控件的 HTML。

| 分类 | `Field` 持有的状态 |
| --- | --- |
| 外壳与排版 | `label`、`hidden_label`、`helper_text`、`hint`、`error`、`tooltip`、`placeholder`、`prefix`/`suffix`、`FieldSlots`、`ColumnSpan`、`inline`、`copyable`、`Assets` |
| 交互与可见性 | `required`、`mark_as_required`、`disabled`、`readonly`、`autofocus`、`visible`、live 绑定与 debounce、Alpine 指令、`sensitive` 敏感标记 |
| 校验与取值管线 | 规则列表 `Vec<Rule>`、提交面转换 `Dehydrate`、取值钩子 `after_state_hydrated` 与展示格式化钩子 `format_state` |

### 3.3 取值时序

渲染期调用 `Field::bind(&self.value, context)` 返回 `(PreparedField, String)`，按固定四步计算当前控件值：

| 顺序 | 阶段 | 行为 |
| --- | --- | --- |
| 1 | 求值默认值 | 计算 `.value(...)` 声明的初始值 |
| 2 | 合并 field store | 若 store 中该路径下存在字符串、数字或布尔标量，则采用 store 值；仅在缺席或值为数组/对象时回退到第 1 步的默认值 |
| 3 | 执行 `after_state_hydrated` | 返回值成为本次渲染的正式字段 state，后续同轮闭包与校验规则读到的均是该值 |
| 4 | 执行 `format_state_using` | 仅转换交给 HTML 控件展示的文本，不改变字段 state |

- 变体入口：布尔控件调用 `Field::bind_bool(&self.flag, context)` 将 `true`、`"true"`、`"1"`、`"on"` 与 `1` 归一为 `bool`（仅 `after_state_hydrated` 生效）；无值装饰型组件调用 `Field::prepare(context)` 仅完成路径限定与错误关联。
- 作用域限定名：控件的 `id`、`name` 与 store 键统一取 `PreparedField::name`（已自动拼上 Repeater 或 Modal 的外层前缀），切勿直接读取未限定的 `self.field.name`。

### 3.4 控件属性与 wrap

`PreparedField` 负责一次性装配 HTML 控件属性并包裹外部表单容器；原生不支持 `readonly` 的选择类控件使用 `choice_control_attributes` 渲染：

```rust
use kxed::plugins::livecell::sdui::{ChoiceControlKind, PreparedField, RenderSink, RenderSsr as _};
use kxed::view::view;

fn plan_card(prepared: &PreparedField<'_>, value: &str, selected: &str, sink: &mut RenderSink<'_>) {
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
    .render_to(sink);
}
```

属性方法与外壳枚举的分工如下：

| 方法 / 类型 | 作用 |
| --- | --- |
| `control_attributes()` | 注入槽位与附加 class、HTML 校验约束、`required`/`disabled`/`readonly`/`autofocus`/`placeholder`、无障碍错误关联、live/bind/restore 绑定及 Alpine 属性 |
| `control_attributes_for(target)` | 单字段包含多个子控件且各自绑定不同 store 路径时，将绑定属性改指 `target` |
| `choice_control_attributes(kind)` | 用于 checkbox/radio/select/range/color：只读时输出 `disabled` + `data-kxed-readonly="true"`（除 `Radio`/`Color` 外附带 `aria-readonly="true"`） |
| `choice_control_attributes_for(target, kind)` | 多子控件选择类字段（如权限矩阵）按子路径生成属性 |
| `wrap(control, FieldChrome::Input, extra)` | 套一层承载 `prefix`/`suffix` 的 `kxed-input-wrap`，外包 `kxed-field`、标签、帮助/错误文本、Tooltip、复制按钮并挂载 `Assets` |
| `wrap(control, FieldChrome::Boolean, extra)` | 标签排在控件右侧，外层附加 `kxed-field-inline` |
| `wrap(control, FieldChrome::Group, extra)` | 原样放入控件不套输入框内层（适用于选项组与富文本容器，需自行决定是否读取 `prefix`） |

- 辅助方法：`set_suffix_if_absent` 在不覆盖调用方 `.suffix()` 的前提下设置默认尾缀；`is_inline()` 读取选项横竖排配置；自定义只读外观通过 `[data-kxed-readonly="true"]` 与 `--kxed-readonly` 编写（见 [SDUI 交互状态](SDUI.md#交互状态)）。
- 乐观交互：选项按钮如需点击当帧反馈，可配合 `$field.select`/`$field.toggle`/`$field.date` 及 `data-livecell-optimistic` 等属性（见 [SDUI 合同的本地先行渲染属性](SDUI.md#本地先行的渲染属性)）。
- 稳定对齐：动态增删的子节点应标记 `data-livecell-key`（morph 按 `data-livecell-key` > `data-livecell-id` > `id` 顺序匹配节点）。

### 3.5 校验

`Rule` 将 HTML 约束属性映射、服务端校验逻辑与报错文案合为一处声明，并通过 `Validator` 在事件处理器中批量执行：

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

在 handler 中校验多个字段（含自定义字段与内置字段混排）：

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
| `Validator::report` / `run` / `run_as` / `run_in` | `report` 将错误直接写入 `EventCtx`；`run` 仅返回错误表；`run_as` 传入 viewer 与操作名；`run_in` 在渲染上下文中自检 |

- 空值规则：空值仅触发 `required` 系列、`accepted`、`declined` 与 `custom` 规则，其余格式规则对空值自动放行，因此 `custom` 闭包需自行判断空值。

### 3.6 提交面

`Dehydrator` 将浏览器写入的原始 field store 清洗、转换并裁剪为业务 handler 所需的干净提交数据：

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
| `saved(cond)` | 控制字段是否保留在提交结果中；默认跟随 `!disabled`（禁用字段在服务端剔除，需要保留时显式设 `.saved(true)`） |

- 局部改写：`Dehydrator::apply` 仅按声明字段原地改写或移除对应路径，表格筛选状态等非表单条目原样保留。

### 3.7 builder 宏清单

`kxed::plugins::livecell::sdui::schema::field_api` 提供完整宏与细粒度子宏，方便为结构体批量生成链式方法。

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

- 命名避让：`field_builders!(T)` 还生成 `prefix_html`、`suffix_html`、`inline`、`extra_attribute`、`sensitive`、`restorable`；`value` 由各字段自定义，自有方法需避开宏已占用的名字。

### 3.8 敏感字段

密码、令牌与一次性验证码字段调用 `.sensitive()` 后不写入 DOM 快照，重挂后保持为空，防止明文滞留页面：

- `.sensitive()` 排除该路径进入 page region 的 `data-livecell-store` 快照，同时省略控件上的 `data-livecell-restore`；非 live 字段仍保留 `data-livecell-bind`，随表单动作正常提交。
- 如需恢复默认快照行为，在链式调用末尾追加 `.restorable()` 即可撤销标记。

## 4. 自定义 Layout

布局组件不绑定字段值或校验规则，而是持有 `SchemaSource` 容器并在渲染期透传 `ClosureCtx` 组织子组件：

<!-- 不编译：style!(file:) 在编译期读取应用 crate 里的 assets/callout.css -->
```rust,ignore
use kxed::plugins::livecell::sdui::layouts::layout_span_builders;
use kxed::plugins::livecell::sdui::schema::field_api::component_asset_builders;
use kxed::plugins::livecell::sdui::{
    Assets, Closure, ClosureCtx, ColumnSpan, ElementKind, IntoClosure, IntoSchema, Lazy,
    RenderSink, RenderSsr as _, Schema, SchemaComponent, SchemaSource,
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
        view! {
            <div class={CALLOUT.default_classes()} style={style.as_deref()}>
                <h3 class={CALLOUT_TITLE.default_classes()}>{title}</h3>
                {Lazy::new(|sink: &mut RenderSink<'_>| self.schema.get(context).render(context, sink))}
            </div>
        }
        .render_to(sink);
    }
}
```

- `IntoSchema` 支持直接传入 `Schema`、数组、`Vec`、最多 12 元元组或按运行期状态动态构建子树的 `Fn(&ClosureCtx) -> Schema` 闭包。
- 必须原样传递当前上下文 `self.schema.get(context).render(context, sink)`，切勿构造 `ClosureCtx::empty()` 导致子字段丢失 store、viewer 与校验错误。
- 隐藏时直接 `return` 不向 `sink` 写入内容，让补丁器移除节点；自身作为多列栅格时可添加 `GridColumns` 成员与 `layout_columns_builders!(columns)`，并将 `GridColumns::declarations(ctx)` 拼入 `style`；样式通过 `sink.merge_assets(&self.assets)` 写入 `AssetCollector` 并自动按哈希去重。

## 5. 自定义 Entry

`Entry` 用于详情描述列表（`<dl>`）中的只读数据展示，以单条业务记录为求值根，实现 `InfolistEntry` 即可与内置项混排进 `Infolist`：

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
        view! {
            <span role="img" aria-label={label.as_str()}>{format!("{percent:.0}%")}</span>
        }
        .render_to(sink);
    }
}

entry_builders!(RatioEntry);
```

`PreparedEntry` 提供的方法如下：

| 方法 | 语义 |
| --- | --- |
| `value()` / `resolved()` | `value()` 取记录原始值；`resolved()` 在字段缺席或 `null` 时回退到 `.default(...)` |
| `state()` | `resolved()` 转成的展示字符串（可能为空串） |
| `placeholder(sink)` / `text_or_placeholder(text, sink)` | 空串渲染占位符，非空经 `RenderSink` 自动 HTML 转义 |
| `ctx()` / `entry()` | 以整条记录为根的 `ClosureCtx` 与底层 `Entry` 配置 |

- 宏选型（位于 `sdui::infolist`）：`entry_builders!(T)` 生成含 `icon`、`color` 的全套装饰方法；值本身代表图标或颜色的组件改用 `entry_common_builders!(T)` 以避免方法重名。
- 默认行为：`Entry::new(name, kind)` 的 `kind` 决定 `<dd>` 的 class，未显式设置 `label` 时按字段路径推导（如 `created_at` -> `Created at`）。

## 6. 自定义 Column

`Column` 用于渲染表格数据列，实现 `TableColumn` 并通过 `PreparedColumn::decorated` 统一挂载图标、链接与复制按钮后，即可放入 `Table::make(&state).column(...)`：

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
| `text()` / `display_text()` | `text()` 处理空值 placeholder；`display_text()` 叠加词数/字符截断与前后缀 |
| `decorated_text(text)` / `decorated(body)` | 为格式化文本或自定义 HTML 节点统一套用列图标、跳转链接与复制按钮 |
| `key()` / `ctx()` | 当前行的稳定主键与以整行记录为根的 `ClosureCtx` |
| `column_builders!(T)` / `column_common_builders!(T)` | 全套列配置宏，或去掉 `icon`/`color`/`size`/`weight` 的精简宏（均已含截断与复制宏 `column_text_builders!()`） |
| `column_link_builders!(T)` / `column_edit_builders!(T)` | 链接列（`url`/`open_in_new_tab`）与行内编辑列（`disabled`/`debounce`，需 `edit` 成员）专用宏 |

- 行内可编辑列：通过 `control(kind, events, debounce)`、`field_target()` 与 `field_path()` 对接表单绑定，并务必调用 `.without_record_link()` 防止点击输入框时触发整行跳转。
- 可见性与样式：列的 `visible` 在表级求值（逐行条件请写在 `cell` 内）；复用内置列装饰样式时调用 `column_style()` 函数。

## 7. 自定义 Widget

仪表盘卡片持有 `WidgetChrome` 并实现 `Widget` trait，标题、描述、页脚、跨列宽度与可见性均由框架自动包裹：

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
        view! { <p>{self.text.as_str()}</p> }.render_to(sink);
    }
}

widget_chrome_builders!(NoteWidget);
```

- `widget_chrome_builders!(T)` 要求字段名为 `chrome`，自动生成 `heading`、`description`、`footer`、`column_span` 与 `visible`。
- Widget 纯粹负责同步渲染，不自行拉取数据、轮询或发事件；数据在页面 `mount`/`event` 中准备，动态刷新走用户交互或 realtime 推送。
- 组合方式：放入 `Widgets::make().widget(...)` 容器使用，或手动实现 `SchemaComponent` 转发给 `render_widget(self, ctx)`。

## 8. ElementKind 主题槽位

`ElementKind` 用于为组件节点声明默认 CSS class 列表（无全局注册表），输入类控件通过 `input_control` 直接复用内置输入框的基础样式：

```rust
use kxed::plugins::livecell::sdui::ElementKind;

const ACME_SWATCH: ElementKind = ElementKind::input_control("acme-swatch");
const ACME_SWATCH_GRID: ElementKind = ElementKind::new("acme-swatch-grid");
```

| 构造函数 | 行为 | 适用元素 |
| --- | --- | --- |
| `ElementKind::new(classes)` | 仅输出传入的 class 字符串 | 布局容器、装饰元素、非输入控件、`<td>`、`<dd>` |
| `ElementKind::input_control(classes)` | 在 `Field::new` 与 `PreparedColumn::control` 路径上自动前置 `kxed-input` 基类，复用标准边框、内边距、焦点环与暗色样式 | 用户直接键入或选择的输入控件 |

- 命名隔离：`kxed-` 前缀归框架内置槽位（如 `ElementKind::BUTTON`、`ElementKind::TEXT_INPUT`）保留，第三方组件务必使用自有 crate 或产品前缀（如 `acme-`）。
- 直接调用 `default_classes()` 仅返回自身声明的 class，可通过 `has_input_base()` 判断是否带有输入框基类标记。

## 9. 样式

### 9.1 允许与禁止

组件样式与脚本统一通过编译期宏或远程 URL 声明，渲染期间写入 `RenderSink` 的 `AssetCollector`，自动去重收集并注入页面 `<head>`。

| 维度 | 允许做法 | 禁止做法 |
| --- | --- | --- |
| 样式来源 | `style!(file: "assets/your.css")`（相对本 crate `Cargo.toml`）、外部 `style!(remote: "https://...")`、语义化 class | 内联 `<style>`、任何原子类 CSS 框架（utility CSS framework）、PostCSS |
| 脚本来源 | `script!(file: "assets/your.js")`（默认 `defer` 归入 `Application` 组，此时 `window.$kxed` 已就绪）；`Alpine.data` 归入 `before_alpine` 组并在 `alpine:init` 内注册 | 内联 `<script>`、在 `before_alpine` 脚本顶层直接读取 `window.$kxed` |
| 资产挂载 | 字段调用 `.style(...)`/`.script(...)`，其他组件用 `component_asset_builders!` 或 `sink.merge_assets(&assets)` | 同一页面重复下发相同哈希的静态文件（`AssetCollector` 自动按内容哈希去重） |

- 脚本加载次序详见 [LIVECELL 第 3 节](LIVECELL.md#3-html-与浏览器运行时)。

### 9.2 响应式

服务端仅输出栅格列数与跨列 CSS 变量，具体媒体查询与容器查询断点统一由框架 `layout.css` 处理。

| CSS 变量 | 作用 | Rust 生成入口 |
| --- | --- | --- |
| `--kxed-cols`、`--kxed-cols-sm`、`--kxed-cols-md`、`--kxed-cols-lg` | 栅格容器在基础、`30rem`、`48rem`、`64rem` 四档断点下的列数 | `layout_columns_builders!(columns)` + `GridColumns::declarations(ctx)` |
| `--kxed-span`、`--kxed-span-sm`、`--kxed-span-md`、`--kxed-span-lg` | 子项在对应断点下横跨的列数（未设档位自动沿断点链向上继承） | `column_span[_sm/_md/_lg]` 或 `layout_span_builders!(span)` + `ColumnSpan::style(ctx)` |

- 组件 CSS 内不另设私有断点；子树如需按父容器宽度响应，在容器上声明 `container-name: kxed` 与 `--kxed-query: inline-size`（注意不要放进按内容自适应宽度的父容器以免塌缩为零宽；`Widgets` 默认已是 `kxed-widgets` 尺寸容器）。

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
  --kxed-role-border: var(--acme-brand);
  --kxed-role-soft: color-mix(in srgb, var(--acme-brand) 14%, transparent);
}
```

- 内置常量包括 `Color::Primary`、`Gray`、`Success`、`Warning`、`Danger`、`Info`；因集合开放不可穷尽 `match`，分支判断使用 `==`。
- `class()` 返回语义类名（与 `.kxed-<role>` 正交组合，不写 `kxed-button-brand` 耦合类），`css_var()` 返回 SVG 或内联样式所需的颜色值（未设 `with_var` 时回退 `currentcolor`）；深浅色统一用 `light-dark()` 切换。

## 10. 浏览器行为

仅在 Alpine CSP 表达式（见 [Alpine CSP 子集](LIVECELL.md#alpine-csp-子集)）、内置 `Alpine.data` 组件、`data-livecell-*` 委托属性、`$get`/`$set` 联动以及常规服务端往返均无法满足时，才编写自定义客户端脚本。

- Alpine 表达式边界：组件入参仅在初始化时读取一次，`x-ref` 归属最近的 `x-data` 根，带点号的全局事件写成 `x-on:kxed:upload-completed.dot.window`。

### 10.1 事件桥接是必答题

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
- 桥接派发的 `new Event('input', { bubbles: true })` 必须开启冒泡；反之，组件在响应 morph 更新时内部触发的同步事件切勿冒泡，避免造成死循环。

### 10.2 用普通脚本注册插件

第三方组件无需引入 npm 包或类型声明，直接编写普通 JS 脚本调用 `window.$kxed.use(...)` 注册幂等插件，并通过 `script!` 按需挂载到组件上：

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

在 Rust 侧将该脚本关联到组件（未渲染该组件的页面不会下载此脚本）：

<!-- 不编译：应用代码里的一句，field 是已有的字段，脚本文件在应用 crate 的 assets/ 下 -->
```rust,ignore
use kxed::plugins::livecell::script;

let field = field.script(script!(file: "assets/acme-swatch.js"));
```

- 插件名须匹配 `^[a-z][a-z0-9:_-]*$`，同名插件全局只执行一次 `setup`，返回的清理闭包在 `runtime.destroyed` 时自动调用。

### 10.3 可用的扩展点

`window.$kxed`（即 `setup(kxed)` 入参）公开了完整的客户端通信、钩子注册与自定义指令接口。

| 成员 | 用途 |
| --- | --- |
| `send(target, payload?)` / `navigate(url)` | 发送单次组件事件或执行站内导航 |
| `request` | `get`、`query`、`post`、`websocket`、`call`、`update`、`batch`、`upload` 结构化通信方法 |
| `fields` / `theme` | `fields.get(path)` / `set(path, value)` 本地读写 field store；`theme` 控制明暗配色 |
| `hook(name, handler, options?)` | 注册生命周期钩子（`options.priority` 范围 `-100..=100`）；所有 hook 同时向 `window` 派发 `kxed:<name>` 事件 |
| `directive(name, events, handler)` | 注册 `data-livecell-<name>` 委托指令（`name` 匹配 `^[a-z][a-z0-9-]*$`） |
| `registerIsland(kind, driver)` | 为 `JsIsland` 注册客户端岛屿驱动（`mount` / `update` / `unmount`），在 DOM morph 刷新时保活外部 JS 实例，返回注销函数 |
| `effect(kind, handler)` / `use(plugin)` | 处理服务端 `Effect::custom(kind, payload)`（保留 kind 会返回 `ProtocolError::ReservedEffectKind`）；安装插件 |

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
| `livecell:expired` | page 已回收、重挂预算耗尽或重载后仍被拒（可取消，默认弹出重新加载模态框） | `{reason}`（`gone`/`remount`/`unauthorized`） |
| `kxed:effect` | 收到未注册处理器的自定义 effect | effect 对象 |

### 10.4 Alpine magics

runtime 在 `alpine:init` 阶段注入四个全局 magic，供模板表达式在不发网络请求的前提下完成本地联动。

| magic | 语义 |
| --- | --- |
| `$get(path)` | 按「已渲染控件 -> `$set` 暂存 -> store 快照」顺序读取裸字段路径（不带 `field:` 前缀），建立 Alpine 响应式依赖 |
| `$set(path, value)` | 本地写入 field store 与绑定控件，不立即发请求，随下次动作批次或重挂一并提交 |
| `$theme` | 明暗模式开关：`mode`（档位）、`resolved`（生效值）、`set(mode)`、`toggle()` |
| `$kxed` | 等同 `window.$kxed` |

- 引用边界：快照中未在客户端改过的集合元素存为 `$ref` 引用（见 [LIVECELL 7.1](LIVECELL.md#71-field-store-与集合引用)），`$get` 遇到引用返回 `undefined`。
- 读后写边界：`$get` 仅用于显隐联动，切勿读出后再拼装整组新值写回（见 [LIVECELL 7.2](LIVECELL.md#72-字段值读写合同)）。
- 注入与原型链防护：表达式字符串必须由服务端生成，严禁拼接用户输入（标识符仅允许字母、数字、`-`、`_`）；含空段、`__proto__`、`constructor`、`prototype`、`$ref` 或超限路径的读写一律拒绝（`get` 回 `undefined`，`set` 回 `false`）。

### 10.5 客户端岛屿 `JsIsland` 与 `registerIsland`

需要嵌入 ECharts、Canvas、代码编辑器或地图等自带复杂 DOM / WebGL 状态的浏览器库时，用 SDUI 的 `JsIsland` 配合 `window.$kxed.registerIsland(kind, driver)` 实现受管生命周期桥接，无需手写 `MutationObserver` 或担心 morph 覆盖画布。

服务端渲染输出两层结构：外层 `.kxed-island` 携带稳定 `data-livecell-key="island:<id>"`、`data-livecell-island-id`、`data-livecell-island-kind`、`data-livecell-island-hash`、可选事件白名单 `data-livecell-island-events` 与转义后的 `<script type="application/json" data-livecell-island-payload>`；内层 `.kxed-island-mount` 标有 `data-livecell-ignore`，morph 时直接跳过该槽位，保证第三方 DOM 与画布实例不被销毁。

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
| `morph` 刷新保活 | 比对 `data-livecell-island-hash`：摘要不变则零开销跳过；摘要变化且驱动提供 `update(instance, payload, ctx)` 时原位更新（返回非 `undefined` 则替换实例句柄），未提供 `update` 或 `kind` 切换时先 `unmount` 再重新 `mount` |
| 自动卸载 | 岛屿节点从文档移除（由 `morph.updated` 与 `MutationObserver` 联合感知）、重新注册同名 `kind`、调用返回的 `dispose()` 或触发 `runtime.destroyed` 时保证恰好执行一次 `unmount(instance, el)` |
| `ctx.emit(eventName, detail?)` | 将交互事件以 `{ method: eventName, params: [detail], metadata: { island, kind } }` 发回当前 Livecell 服务端组件；当服务端通过 `JsIsland::on_event` 声明了事件白名单时，未声明的事件名会被客户端直接拒绝 |

## 11. 数据与生命周期

组件 `render` 纯粹同步执行且严禁直连 SQL，所有异步查询均放在 `mount`、`event`、`info` 或 `query` 中通过服务层或 `RecordSource` 完成：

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
| `MountReason::Remount` | 旧节点离线后在新节点恢复页面 | 严禁重做一次性写入，避免将单次用户操作放大为多次 |

- 数据源包装：`TableState::new` 直接接收实现体；跨多处复用时用 `SharedRecordSource::new` 或闭包辅助函数 `record_loader(closure)`。
- 查询与分页：`TableQuery` 提供搜索、排序、分组、筛选及 1-based `page()` / 0-based `offset()`；游标分页用 `RecordPage::with_more(true)`，汇总与分组通过 `with_summaries` / `with_groups` 返回。

## 12. 多实例边界

集群部署（N>1）无需网关开启 sticky session，由带 Pinned Tag 的 page token 透明转发并在节点切换时利用快照自动重挂，自定义组件需遵守以下状态与存储边界：

| 维度 | 跨节点与重挂规则 |
| --- | --- |
| Rust 结构体私有字段 | 重挂会执行全新 `mount`，必须跨重挂保留的数据应放入 field store（`Field`）、URL 查询串或外部数据库 |
| Alpine `x-data` 与上传流 | 纯前端 UI 态与在途上传进度重挂后重置，切勿在 `x-data` 中存放业务状态 |
| 文件上传 `UploadHandler` | 必须写入全集群共享存储（如对象存储或共享卷），写单机本地目录会导致跨节点读取失败 |
| 静态资产与 `local_dir` | `style!(file:)` / `script!(file:)` 在编译期全局注册，任一节点均可按 `<hash>/<path>` 响应（手写 `AssetSource::File` 仅渲染节点可服务）；配置 `livecell.assets.local_dir` 时各节点文件内容必须完全一致 |

## 13. 测试

自定义组件测试只针对公开 API 与输出 HTML/协议消息做断言，不检查内部源码文本或注释。

### 13.1 单元级：直接渲染断言

使用 `Schema::render(&ClosureCtx::empty())` 可脱离 runtime 直接校验外壳结构、槽位 class、错误态属性（`kxed-field-invalid`、`data-livecell-error-for`）与链式 builder 效果：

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

组件自有的前端插件脚本由所属 crate 自行测试；框架内置浏览器运行时的测试位于 `crates/livecell` 下并通过 `vp test` 执行。

## 14. 交付前检查

- 依赖与拆分：组件 crate 仅依赖 `kxed-livecell`（按需开启 `sdui` 特性），不反向依赖 `kxed` facade；单个 `.rs` 文件不超过 350 物理行、连续注释不超过 3 行，超限按职责拆分子模块。
- 样式与命名：自定义槽位与语义色 class 使用自有前缀（不用 `kxed-`）；不使用原子类 CSS 框架（utility CSS framework）或 PostCSS，CSS 与 Rust 代码不按列宽折行。
- 渲染与安全：`render` 内不含 `.await` 或 SQL；所有外部文本经 `view!` 与 `RenderSink` 自动 HTML 转义，使用 `PreEscaped` 处必须在文档中注明清洗责任。
- 交互与恢复：自定义前端事件已桥接为隐藏输入载体上的冒泡 `input` 事件；需跨重挂保留的状态存放在 field store、URL 或外部存储中。
- 测试覆盖：单测覆盖外壳结构、槽位 class、错误态与链式 builder，并包含至少一次 `LivecellRuntime` 进程级真实往返断言。

## 15. 常见排错

| 现象 | 原因 | 解决方法 |
| --- | --- | --- |
| 自定义组件在 `Repeater` 或弹窗内表单值串位 | 直接读取了未限定的 `self.field.name` 作为控件 `id` / `name` | 统一使用 `Field::bind` 返回的 `prepared.name`（已自动带上外层作用域前缀） |
| 嵌套布局内的子字段丢失了已填值与错误提示 | 在自定义 Layout 的 `render_schema` 中构造了 `ClosureCtx::empty()` | 原样透传外层上下文 `self.schema.get(context).render(context)` |
| 自定义前端控件改动后服务端收不到更新 | 浏览器 runtime 只监听原生输入载体上的冒泡事件 | 将 `prepared.control_attributes()` 挂在隐藏 `input` 上，并在自定义脚本中派发 `{ bubbles: true }` 的 `input` 事件 |
| 报错找不到样式文件 `assets/xxx.css` | `style!(file: ..)` 在编译期按所属 crate 的 `Cargo.toml` 相对路径读取文件 | 确认 CSS 文件路径相对于当前子包的 `Cargo.toml` 存在且无拼写错误 |
