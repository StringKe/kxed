mod check;
mod credentials;
mod dotenv;
mod error;
mod layer;
mod loader;
mod repository;
mod secret_files;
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
#[cfg(feature = "fuzz")]
#[doc(hidden)]
pub use credentials::fuzz_entry as credentials_fuzz_entry;
#[doc(hidden)]
pub use credentials::{CredentialsFile, MAX_CREDENTIALS_BYTES};
pub use error::{config_schema_error, ConfigError};
pub use loader::ConfigLoader;
pub use repository::{ConfigRepository, ConfigSection};
pub use secrecy::{ExposeSecret, SecretBox as Secret, SecretString};
pub use selector::ConfigLayout;
pub use sources::{ConfigSources, EnvironmentOrigin};

#[cfg(test)]
mod check_tests;
#[cfg(test)]
mod layer_tests;
#[cfg(all(test, unix))]
mod source_tests;
#[cfg(test)]
mod tests;
