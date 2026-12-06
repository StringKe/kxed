//! 为 kxed 提供功能开关：开关与缺省放量在代码里声明，按 scope 的强制开关存进业务库的 `kxed_features`，全部进程读同一张表并按 `features.refresh_interval` 重读。合同见 README。
//!
//! ```
//! use kxed_core::{AppCtx, AppErr};
//! use kxed_plugins::features::{AppCtxFeatures, FeatureRollout, FeaturesPlugin};
//!
//! fn plugin() -> FeaturesPlugin {
//!     FeaturesPlugin::new().with_feature("billing-v2", FeatureRollout::percent(10))
//! }
//!
//! async fn invoice(ctx: AppCtx, account: u64) -> Result<&'static str, AppErr> {
//!     let scope = format!("account:{account}");
//!     if ctx.features()?.is_active("billing-v2", &scope).await? {
//!         return Ok("v2");
//!     }
//!     Ok("v1")
//! }
//! ```

mod commands;
mod config;
mod ctx;
mod error;
#[cfg(all(feature = "features", feature = "livecell-fly"))]
mod fly;
mod handle;
mod layer;
mod meta;
mod plugin;
mod rollout;
mod store;

pub use config::FeaturesConfig;
pub use ctx::AppCtxFeatures;
pub use error::FeaturesError;
#[cfg(all(feature = "features", feature = "livecell-fly"))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "features", feature = "livecell-fly"))))]
pub use fly::FeaturesPage;
pub use handle::{
    FeatureScopeOverride, FeatureSnapshot, FeatureSummary, Features, MAX_FEATURE_NAME_BYTES,
    MAX_SCOPE_BYTES,
};
pub use layer::{require_feature, RequireFeature, RequireFeatureService};
pub use meta::FeatureMeta;
pub use plugin::FeaturesPlugin;
pub use rollout::FeatureRollout;
pub use store::{FEATURES_TABLE, MAX_OVERRIDES};

#[cfg(doctest)]
mod readme_examples {}
