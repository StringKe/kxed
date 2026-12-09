//! 为 kxed 提供运行期动态配置与特性开关：
//! - [`groups`]：强类型配置组（`#[derive(SettingsGroup)]`），整组存进 `kxed_settings` 并带乐观版本控制；
//! - [`flags`]：特性开关与按 scope 灰度放量，强制覆盖存进 `kxed_features`；
//!
//! 两者共享同一份 `[settings]` 配置段（`settings.refresh_interval`）、同一套后台定时刷新任务与 Fly 运维入口。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::settings::{AppCtxFeatures, AppCtxSettings, FeatureRollout, SettingsGroup, SettingsPlugin};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(SettingsGroup, Serialize, Deserialize, Default)]
//! struct Billing {
//!     trial_days: u32,
//!     invoice_prefix: String,
//! }
//!
//! fn plugin() -> SettingsPlugin {
//!     SettingsPlugin::new().with_feature("billing-v2", FeatureRollout::percent(10))
//! }
//!
//! async fn extend_trial(ctx: AppCtx, account: u64) -> Result<i64, AppErr> {
//!     let scope = format!("account:{account}");
//!     if ctx.features()?.is_active("billing-v2", &scope).await? {
//!         let (mut billing, version) = ctx.settings::<Billing>().await?;
//!         billing.trial_days += 7;
//!         return ctx.save_settings(&billing, version).await;
//!     }
//!     Ok(0)
//! }
//! ```

mod config;
pub mod flags;
#[cfg(any(
    feature = "settings-fly",
    all(feature = "settings", feature = "livecell-fly")
))]
mod fly;
pub mod groups;
mod plugin;
mod tables;

/// `#[derive(SettingsGroup)]` 展开时引用的路径，应用不直接使用。
#[doc(hidden)]
pub mod __private {
    pub use crate::settings::groups::registry::GroupRegistration;
    pub use kxed_core::__inventory as inventory;
}

pub use config::SettingsConfig;
pub use flags::{
    require_feature, AppCtxFeatures, FeatureFlagStore, FeatureMeta, FeatureOverrideRow,
    FeatureRollout, FeatureScopeConfig, FeatureScopeLoader, FeatureScopeOverride, FeatureSnapshot,
    FeatureStoreFuture, FeatureSummary, Features, FeaturesError, RequireFeature,
    RequireFeatureService, ScopeOption, ScopeOptionsFuture, SqlFeatureFlagStore, FEATURES_TABLE,
    MAX_FEATURE_NAME_BYTES, MAX_OVERRIDES, MAX_SCOPE_BYTES,
};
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
pub use fly::{FeaturesPage, SettingsPage};
pub use groups::{
    AppCtxSettings, SettingsError, SettingsField, SettingsFieldKind, SettingsGroup, SettingsRow,
    SettingsStore, SettingsStoreFuture, SqlSettingsStore, MAX_SETTINGS_BYTES, SETTINGS_TABLE,
};
pub use plugin::SettingsPlugin;
pub use tables::{
    SettingsTables, SettingsTablesError, DEFAULT_FEATURES_TABLE,
    DEFAULT_FEATURES_WRITE_LOCK_TABLE, DEFAULT_SETTINGS_TABLE,
};

#[cfg(doctest)]
mod readme_examples {}
