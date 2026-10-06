# kxed-plugin-templates

`kxed-plugin-templates` 是官方服务端模板 plugin，用 MiniJinja 从 `templates.dir` 加载模板。`.html` 与 `.xml` 模板自动转义；渲染失败统一返回 500，细节只写日志。

```toml
[dependencies]
kxed-core = { git = "https://github.com/StringKe/kxed.git" }
kxed-plugin-templates = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，并照抄[仓库 README 快速开始](../../README.md#快速开始)的 `[patch.crates-io]`。

应用可以直接把 `TemplatesPlugin` 注册到 `kxed-core` lifecycle，也可以启用 `kxed` 的 `templates` feature 后使用 `kxed::plugins::templates`。开发期需要改模板即生效时，启用 crate feature `autoreload`（facade 为 `templates-autoreload`）。

## 用法

Plugin start 发布 `Templates`。handler 引入 `AppCtxTemplates` 后调用 `ctx.render_template(name, context)`，返回 `Result<Html<String>, AppErr>`。

```rust
use axum::response::Html;
use kxed_core::{AppCtx, AppErr};
use kxed_plugin_templates::{AppCtxTemplates, TemplatesPlugin};

async fn home(ctx: AppCtx) -> Result<Html<String>, AppErr> {
    ctx.render_template("home.html", serde_json::json!({ "user": "ada" }))
}

let plugin = TemplatesPlugin::new().with_env(|env| {
    env.add_filter("shout", |value: String| value.to_uppercase());
});
```

`with_env` 注册过滤器、函数与全局变量。`templates.autoreload` 开启时，每次重建 `Environment` 都会再调用一次。

## Config

| key | default | contract |
| --- | --- | --- |
| `templates.dir` | `templates` | 非空路径，相对路径按进程工作目录解析；start 时目录不存在则启动失败；多进程间必须一致 |
| `templates.autoreload` | `false` | `true` 时每次渲染前检查目录变化并重建 `Environment`；未启用 `autoreload` feature 时 start 失败 |

环境变量按 `KXED__TEMPLATES__DIR` 这样的双下划线分层。

API 文档在本地用 `cargo doc --locked -p kxed-plugin-templates --open` 生成。
