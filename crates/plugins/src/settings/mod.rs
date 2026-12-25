//! 为 kxed 提供运行期动态配置组（[`groups`]）与特性开关/灰度放量（[`flags`]）。
//! 两者共享 `[settings]` 配置段、后台定时刷新任务与 Fly 运维入口。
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

mod comments;
mod config;
mod events;
#[cfg(all(test, any(feature = "domain-events", feature = "i18n-db")))]
mod events_tests;
pub mod flags;
#[cfg(any(
    feature = "settings-fly",
    all(feature = "settings", feature = "livecell-fly")
))]
mod fly;
pub mod groups;
mod plugin;
mod tables;
mod trace;

/// `#[derive(SettingsGroup)]` 展开时引用的路径，应用不直接使用。
#[doc(hidden)]
pub mod __private {
    pub use crate::settings::groups::registry::GroupRegistration;
    pub use kxed_core::__inventory as inventory;
}

pub use config::SettingsConfig;
pub use events::{
    DEFAULT_EVENT_CHANNEL_CAPACITY, FeatureFlagChangeAction, FeatureFlagChangedEvent,
    SettingChangedEvent, SettingsChangeEvent, SettingsEventBus,
};
pub use flags::{
    AppCtxFeatures, FEATURES_TABLE, FeatureFlagStore, FeatureMeta, FeatureOverrideRow,
    FeatureRollout, FeatureScopeConfig, FeatureScopeLoader, FeatureScopeOverride, FeatureSnapshot,
    FeatureStoreFuture, FeatureSummary, Features, FeaturesError, MAX_FEATURE_NAME_BYTES,
    MAX_OVERRIDES, MAX_SCOPE_BYTES, RequireFeature, RequireFeatureService, ScopeOption,
    ScopeOptionsFuture, SqlFeatureFlagStore, require_feature,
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
    AppCtxSettings, MAX_SETTINGS_BYTES, SETTINGS_TABLE, SettingsError, SettingsField,
    SettingsFieldKind, SettingsGroup, SettingsRow, SettingsStore, SettingsStoreFuture,
    SqlSettingsStore,
};
pub use plugin::{SettingsCapability, SettingsPlugin};
pub use tables::{
    DEFAULT_FEATURES_TABLE, DEFAULT_FEATURES_WRITE_LOCK_TABLE, DEFAULT_SETTINGS_TABLE,
    SettingsTables, SettingsTablesError,
};

#[cfg(doctest)]
mod readme_examples {}
