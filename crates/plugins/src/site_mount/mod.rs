//! 按主机名挂载网站产物：运行期可改的主机映射、对象存储按需拉取与本机缓存、sha256 校验、目录首页与 404、ETag/Range 和 HTML 占位钩子。

mod cache;
mod config;
mod ctx;
mod error;
mod hook;
mod host;
mod manifest;
mod path;
mod plugin;
mod range;
mod registry;
mod response;
mod serve;
mod state;

pub(crate) use manifest::SiteMountManifest;
pub(crate) use state::SiteMountState;

pub use config::SiteMountConfig;
pub use ctx::AppCtxSiteMount;
pub use error::SiteMountError;
pub use hook::{SiteMountHtmlHook, SiteMountHtmlRequest};
pub use plugin::{SiteMountCapability, SiteMountPlugin};
pub use registry::{SiteMountArtifact, SiteMountRegistry};
