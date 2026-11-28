# SDUI 组件库

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-livecell-sdui` 是通用的服务端驱动 UI 组件库，提供声明式 `Schema`、表单字段、校验规则、数据表格、只读详情、统计图表、弹窗抽屉与导航外壳。在 `kxed` 主包中启用 `livecell-sdui` feature 后，直接从 `kxed::plugins::livecell::sdui` 导入全部组件与底层 `kxed-livecell` 类型。

## 快速上手

业务应用推荐启用主包 `kxed = { version = "0.0.1-alpha", features = ["livecell-sdui"] }`（见[仓库 README 快速开始](../../../README.md#快速开始)）。单独依赖本组件库时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-livecell-sdui = "0.0.1-alpha"
```

- 本 crate 默认编入全部通用组件及 `en`、`hi`、`zh-CN` 三语内置文案，无额外必选 feature，可脱离管理后台独立用于任意 Web 产品。
- 在 `kxed` 应用中启用 `livecell-sdui` feature 后，从 `kxed::plugins::livecell::sdui` 导入相同 API。

```rust
use kxed_livecell_sdui::{Button, ComponentEvent, EventCtx, Html, LiveComponent, LiveError, LiveResult, LivecellRuntime, RenderCtx, Schema, SchemaRender, Section, TextInput};

#[derive(Default)]
struct Profile {
    name: String,
}

impl LiveComponent for Profile {
    async fn event(&mut self, event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        match event.target.as_str() {
            "field:name" => self.name = event.payload["value"].as_str().unwrap_or_default().to_owned(),
            "save" => {}
            other => return Err(LiveError::not_found(format!("unknown event {other}"))),
        }
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> Html {
        ctx.render(Section::make("Profile").schema(
            Schema::new()
                .component(TextInput::make("name").label("Name").value(self.name.clone()).required().live())
                .component(Button::make("Save").action("save").primary()),
        ))
    }
}

let runtime = LivecellRuntime::default();
runtime.page("/profile", Profile::default).unwrap();
```

## 核心入口

| 核心入口 | 职责 |
| --- | --- |
| `Schema`、`SchemaRender`、`Closure` | 声明式组件组合与渲染期惰性求值，经 `ctx.render(..)` 输出 `Html` |
| `TextInput`、`Select`、`DatePicker`、`RichText` 等字段 | 表单输入、即时回传（`.live()`）、客户端先行反馈与无障碍外壳 |
| `Rule`、`Validator`、`Dehydrator`、`FormState` | 浏览器与服务端同源校验规则、白名单脱水提交面与绑定 procedure 的表单 |
| `Table`、`TableState`、`RecordSource` | URL 同步分页、双向游标、搜索、多排布筛选、排序、树形行与批量操作 |
| `Infolist`、`Widgets`、`StatWidget`、`ChartWidget` | 只读描述列表与服务端内联 SVG 统计图表卡片 |
| `Action`、`Button`、`Modal`、`Drawer`、`Menu` | 结构化动作调用、确认弹窗、侧滑抽屉与下拉菜单 |
| `PanelLayout`、`Navigation`、`ElementKind`、`field_builders!` | 三段式面板骨架、异步权限裁剪导航，以及无需注册表的自定义组件扩展 |

使用边界：

- `render` 保持纯同步求值，异步查询与写入均在组件的 `mount` 或 `event` 中完成，组件自身不执行 SQL。
- 样式统一使用普通 CSS 文件、语义 class 或 `style!` 宏；需要开箱即用的管理后台 Resource 与 CRUD 页面时，使用上层 [Fly 应用层](../fly/README.md)。

## 功能导航与本地验证

- [SDUI 组件合同](docs/SDUI.md)：完整字段、动作、弹窗、详情、图表卡片、导航与账户表单参考。
- [字段事件](docs/SDUI.md#字段事件) · [校验与提交面](docs/SDUI.md#校验与提交面) · [表格](docs/SDUI.md#表格) · [界面语言](docs/SDUI.md#界面语言)：核心交互子系统详解。
- [自定义组件指南](docs/LIVECELL-COMPONENT.md) 与 [自定义字段示例](../../../examples/livecell-custom-field/README.md)：在不修改框架源码的前提下扩展自有字段、表格列、Entry 与 Widget。

本地验证命令：

```bash
cargo test --locked -p kxed-livecell-sdui
cargo check --locked -p kxed-example-livecell-custom-field
```
