//! kxed facade 与官方 plugin 共用的 framework kernel。
//! 负责配置、进程能力、plugin SPI、lifecycle、health 和 task ownership。

mod capability;
mod config;
mod execution;
mod kind;
pub mod plugin;
mod request;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

pub use capability::{ProcessCapabilities, ProcessTopology};

pub use config::{
    ConfigError, ConfigLoader, ConfigRepository, ConfigSection, ExposeSecret, Secret, SecretString,
};
#[doc(hidden)]
pub use execution::{execution_origin, within_execution_origin, ExecutionOrigin};
#[doc(hidden)]
pub use kind::kind_of;
pub use request::{
    Identity, IdentityError, IdentitySetError, RequestContext, MAX_IDENTITY_METADATA_ENTRIES,
    MAX_IDENTITY_METADATA_KEY_BYTES, MAX_IDENTITY_METADATA_VALUE_BYTES,
};
