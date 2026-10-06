//! 为 kxed 提供 MiniJinja 服务端模板：从 `templates.dir` 加载，`.html` 与 `.xml` 自动转义，
//! 渲染失败统一返回 500 且细节只写日志。
//!
//! ```
//! use axum::response::Html;
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugin_templates::{AppCtxTemplates, TemplatesPlugin};
//!
//! async fn home(ctx: AppCtx) -> Result<Html<String>, AppErr> {
//!     ctx.render_template("home.html", serde_json::json!({ "user": "ada" }))
//! }
//!
//! let plugin = TemplatesPlugin::new().with_env(|env| {
//!     env.add_filter("shout", |value: String| value.to_uppercase());
//! });
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod plugin;
mod render;

pub use config::TemplatesConfig;
pub use minijinja;
pub use plugin::{TemplatesCapability, TemplatesPlugin};
pub use render::{AppCtxTemplates, Templates};
