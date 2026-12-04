#[doc(hidden)]
pub use kxed_plugins::settings::__private;
#[cfg(any(feature = "settings-fly", feature = "livecell-fly"))]
#[cfg_attr(
    docsrs,
    doc(cfg(any(feature = "settings-fly", feature = "livecell-fly")))
)]
pub use kxed_plugins::settings::SettingsPage;
pub use kxed_plugins::settings::{
    AppCtxSettings, SettingsConfig, SettingsError, SettingsField, SettingsFieldKind, SettingsGroup,
    SettingsPlugin, MAX_SETTINGS_BYTES, SETTINGS_TABLE,
};
