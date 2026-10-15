mod check;
mod dotenv;
mod error;
mod layer;
mod loader;
mod repository;
mod secret;
mod selector;
mod source;
mod sources;
mod text;
mod unclaimed;

#[doc(hidden)]
pub use check::ConfigCheckOutcome;
pub use check::{
    check_registered_sections, check_sections, section_checks, unregistered_owner_sections,
    SectionCheck,
};
pub use error::{config_schema_error, ConfigError};
pub use loader::ConfigLoader;
pub use repository::{ConfigRepository, ConfigSection};
pub use secret::{ExposeSecret, Secret, SecretString};
pub use sources::{ConfigSources, EnvironmentOrigin};

#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(all(test, unix))]
mod source_tests;
#[cfg(test)]
mod tests;
