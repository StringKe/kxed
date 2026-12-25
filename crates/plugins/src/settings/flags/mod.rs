//! 运行期特性开关与按 scope 灰度放量：在代码里声明默认放量，强制覆盖存进 `kxed_features` 并按 `settings.refresh_interval` 刷新。

mod commands;
mod ctx;
mod error;
pub(crate) mod handle;
mod layer;
mod meta;
mod rollout;
mod snapshot;
pub(crate) mod store;

pub use ctx::AppCtxFeatures;
pub use error::FeaturesError;
pub use handle::{
    FeatureScopeOverride, FeatureSnapshot, FeatureSummary, Features, MAX_FEATURE_NAME_BYTES,
    MAX_SCOPE_BYTES,
};
pub use layer::{RequireFeature, RequireFeatureService, require_feature};
pub use meta::{
    FeatureMeta, FeatureScopeConfig, FeatureScopeLoader, ScopeOption, ScopeOptionsFuture,
};
pub use rollout::FeatureRollout;
pub use store::{
    FEATURES_TABLE, FeatureFlagStore, FeatureOverrideRow, FeatureStoreFuture, MAX_OVERRIDES,
    SqlFeatureFlagStore,
};
