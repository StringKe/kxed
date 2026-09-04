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

字段值存储、morph、wire protocol、upload 和 browser runtime 属于 `kxed-livewire`。本 crate 不实现 Admin、Resource、ORM CRUD、权限模型或完整设计系统；组件树不直接执行 SQL，业务写操作在 component event handler 中经应用 service 完成。

样式使用普通 CSS 文件、语义 class 或组件内 `style!`，不使用 Tailwind CSS、utility CSS framework 或 PostCSS。

完整合同见仓库中的 `docs/LIVEWIRE.md`。

API 文档：https://docs.rs/kxed-livewire-sdui
