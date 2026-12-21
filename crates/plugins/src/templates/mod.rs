//! 为 kxed 提供 MiniJinja 服务端模板：从 `templates.dir` 加载，`.html`、`.htm` 与 `.xml`（含 `.j2` 等后缀）自动转义，响应 `Content-Type` 与转义按同一判定；渲染失败统一返回 500 且细节只写日志。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::templates::{AppCtxTemplates, Rendered, TemplatesPlugin};
//!
//! async fn home(ctx: AppCtx) -> Result<Rendered, AppErr> {
//!     ctx.render_template("home.html", serde_json::json!({ "user": "ada" }))
//! }
//!
//! let plugin = TemplatesPlugin::new().with_env(|env| {
//!     env.add_filter("shout", |value: String| value.to_uppercase());
//! });
//! ```

mod builtins;
mod config;
mod ctx;
mod embedded;
mod error_pages;
#[cfg(feature = "templates-autoreload")]
mod fingerprint;
mod form_errors;
mod head;
mod plugin;
#[cfg(test)]
mod plugin_tests;
mod render;
mod rendered;
mod request_ctx;
mod sites;
pub(crate) use crate::sync;
mod trace;
mod watch;

pub use config::{SiteTemplatesConfig, TemplatesConfig};
pub use ctx::AppCtxTemplates;
pub use embedded::EmbeddedTemplates;
pub use form_errors::TemplateFormErrors;
pub use minijinja;
pub use plugin::{TemplatesCapability, TemplatesPlugin};
pub use render::Templates;
pub use rendered::Rendered;

#[cfg(doctest)]
mod readme_examples {}
