//! 本地 MaxMind MMDB 地理与自治系统号（ASN）查询、`require_country` 国家路由守卫及后台热更新插件。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr, ClientIp};
//! use kxed_plugin_ip::{AppCtxIp, IpInfo};
//!
//! async fn welcome(ctx: AppCtx, ClientIp(ip): ClientIp) -> Result<String, AppErr> {
//!     let country = ctx.ip_info(ip)?.and_then(|info| info.country);
//!     Ok(country.unwrap_or_else(|| "unknown".to_owned()))
//! }
//!
//! async fn region(info: IpInfo) -> String {
//!     info.region.unwrap_or_default()
//! }
//! ```

#![cfg_attr(docsrs, feature(doc_cfg))]

mod config;
mod ctx;
mod database;
mod error;
mod layer;
mod plugin;
#[cfg(feature = "update")]
mod update;

pub use config::{IpConfig, IpUpdateConfig};
pub use ctx::AppCtxIp;
pub use database::{IpDatabase, IpInfo};
pub use error::IpError;
pub use layer::{require_country, RequireCountry, RequireCountryService};
pub use plugin::IpPlugin;

#[cfg(doctest)]
#[doc = include_str!("../README.md")]
mod readme_examples {}
