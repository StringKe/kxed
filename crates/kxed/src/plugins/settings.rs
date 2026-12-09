#[doc(hidden)]
pub use kxed_plugins::settings::__private;
pub use kxed_plugins::settings::{flags, groups};
#[cfg(any(feature = "settings-fly", feature = "livecell-fly"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "settings-fly", feature = "livecell-fly")))
)]
pub use kxed_plugins::settings::{FeaturesPage, SettingsPage};
pub use kxed_plugins::settings::{
    require_feature, AppCtxFeatures, AppCtxSettings, FeatureMeta, FeatureRollout,
    FeatureScopeConfig, FeatureScopeLoader, FeatureScopeOverride, FeatureSnapshot, FeatureSummary,
    Features, FeaturesError, RequireFeature, RequireFeatureService, ScopeOption,
    ScopeOptionsFuture, SettingsConfig, SettingsError, SettingsField, SettingsFieldKind,
    SettingsGroup, SettingsPlugin, FEATURES_TABLE, MAX_FEATURE_NAME_BYTES, MAX_OVERRIDES,
    MAX_SCOPE_BYTES, MAX_SETTINGS_BYTES, SETTINGS_TABLE,
};
