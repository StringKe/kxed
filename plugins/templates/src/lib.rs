//! 为 kxed 提供 MiniJinja 服务端模板：从 `templates.dir` 加载，`.html`、`.htm` 与 `.xml`（含 `.j2` 等后缀）自动转义，响应 `Content-Type` 与转义按同一判定；渲染失败统一返回 500 且细节只写日志。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugin_templates::{AppCtxTemplates, Rendered, TemplatesPlugin};
//!
//! async fn home(ctx: AppCtx) -> Result<Rendered, AppErr> {
//!     ctx.render_template("home.html", serde_json::json!({ "user": "ada" }))
//! }
//!
//! let plugin = TemplatesPlugin::new().with_env(|env| {
//!     env.add_filter("shout", |value: String| value.to_uppercase());
//! });
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod error_pages;
#[cfg(feature = "autoreload")]
mod fingerprint;
mod plugin;
mod render;
mod sync;
mod watch;

pub use config::TemplatesConfig;
pub use ctx::AppCtxTemplates;
pub use minijinja;
pub use plugin::{TemplatesCapability, TemplatesPlugin};
pub use render::{Rendered, Templates};

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
