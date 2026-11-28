//! 为 kxed 提供运行期设置：设置组在代码里声明，整组存进业务库的 `kxed_settings` 并带版本，全部进程读同一张表并按 `settings.refresh_interval` 重读。合同见 README。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::settings::{AppCtxSettings, SettingsGroup};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(SettingsGroup, Serialize, Deserialize, Default)]
//! struct Billing {
//!     trial_days: u32,
//!     invoice_prefix: String,
//! }
//!
//! async fn extend_trial(ctx: AppCtx) -> Result<i64, AppErr> {
//!     let (mut billing, version) = ctx.settings::<Billing>().await?;
//!     billing.trial_days += 7;
//!     ctx.save_settings(&billing, version).await
//! }
//! ```

mod config;
mod ctx;
mod error;
#[cfg(test)]
mod error_tests;
#[cfg(any(
    feature = "settings-fly",
    all(feature = "settings", feature = "livecell-fly")
))]
mod fly;
mod group;
mod handle;
mod plugin;
mod registry;
mod store;

/// `#[derive(SettingsGroup)]` 展开时引用的路径，应用不直接使用。
#[doc(hidden)]
pub mod __private {
    pub use crate::settings::registry::GroupRegistration;
    pub use kxed_core::__inventory as inventory;
}

pub use config::SettingsConfig;
pub use ctx::AppCtxSettings;
pub use error::SettingsError;
#[cfg(any(
    feature = "settings-fly",
    all(feature = "settings", feature = "livecell-fly")
))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(
        feature = "settings-fly",
        all(feature = "settings", feature = "livecell-fly")
    )))
)]
pub use fly::SettingsPage;
pub use group::{SettingsField, SettingsFieldKind, SettingsGroup};
pub use kxed_macros::SettingsGroup;
pub use plugin::SettingsPlugin;
pub use store::{MAX_SETTINGS_BYTES, SETTINGS_TABLE};

#[cfg(doctest)]
mod readme_examples {}
