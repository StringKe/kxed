# kxed-livecell-sdui

`kxed-livecell-sdui` 是类似 Flux UI 的通用组件库，提供 Schema、字段、布局、动作、表格、详情、仪表盘、导航和主题槽位。它依赖并 re-export `kxed-livecell`，可以独立用于不同产品，不依赖 Fly、facade 或 Fabric。

## 使用

```toml
[dependencies]
kxed-livecell-sdui = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，见[仓库 README 快速开始](../../../README.md#快速开始)。

在 kxed 应用中启用 `livecell-sdui`，从 `kxed::plugins::livecell::sdui` 导入相同类型。

```rust,ignore
use kxed_livecell_sdui::{Html, RenderContext, SchemaRender, Section, TextInput};

fn render(context: &RenderContext<'_>) -> Html {
    context.render(
        Section::make("Profile")
            .schema([TextInput::make("name").label("Name").required().live()]),
    )
}
```

`render` 同步求值。数据由应用在 mount 或 event 中取得，基础组件不执行 SQL 或业务 service。Resource 与 CRUD 页面使用独立的 [Fly crate](../fly/README.md)。

Fly 在 SDUI 上组合后台应用，拥有 Panel、Resource、账户、租户流程与后台设计规范。SDUI 提供通用结构、事件、样式接口和无障碍行为，不包含 Fly 的 Ant Design 主题或管理业务规则。

## 功能与文档

- [字段事件](../../../docs/SDUI.md#字段事件)：input、focus、blur、change、Enter、debounce 与 throttle。
- [表格](../../../docs/SDUI.md#表格)：标准分页、双向游标、搜索、筛选、排序、分组和行选择。
- [校验与提交面](../../../docs/SDUI.md#校验与提交面)：服务端规则、字段转换与敏感值。
- [界面语言](../../../docs/SDUI.md#界面语言)：内置 en 与 zh-CN 文案，`kxed_livecell_sdui::i18n::catalog()` 预装它们，应用追加自己的 FTL。
- [组件合同](../../../docs/SDUI.md)：动作、弹窗、详情、Widget、导航和账户表单。
- [扩展指南](../../../docs/LIVECELL-COMPONENT.md)：自定义字段、列、Entry、Widget 和主题槽位。
- [自定义字段示例](../../../examples/livecell-custom-field/README.md)：仓库外类型与内置组件组合。

默认样式的颜色、阴影、圆角与主题配色参照 Mantine，外部参考见 [REFERENCES](../../../docs/REFERENCES.md#sdui-与应用开发)。样式使用普通 CSS 文件、语义 class 或 `style!`。浏览器协议与资产交付由 [runtime](../engine/README.md) 负责。

## 本地验证

```bash
cargo test --locked -p kxed-livecell-sdui
cargo check --locked -p kxed-example-livecell-custom-field
```
