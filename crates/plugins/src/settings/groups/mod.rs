//! 运行期强类型配置组：按 `#[derive(SettingsGroup)]` 声明，整组存进 `kxed_settings` 并带乐观版本控制。

mod ctx;
mod error;
#[cfg(test)]
mod error_tests;
mod group;
pub(crate) mod handle;
#[cfg(test)]
mod handle_tests;
pub(crate) mod registry;
pub(crate) mod store;

pub use ctx::AppCtxSettings;
pub use error::SettingsError;
pub use group::{SettingsField, SettingsFieldKind, SettingsGroup};
pub use kxed_macros::SettingsGroup;
pub use store::{
    MAX_SETTINGS_BYTES, SETTINGS_TABLE, SettingsRow, SettingsStore, SettingsStoreFuture,
    SqlSettingsStore,
};
