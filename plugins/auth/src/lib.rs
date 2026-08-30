//! 为 kxed 提供 JWT authentication 与有界 Argon2 password verification。

mod config;
mod jwt;
mod jwt_config;
mod layer;
mod password;
mod plugin;

pub use config::{AuthConfig, AuthPolicy, PasswordConfig};
pub use jwt_config::{IdentityClaimConfig, JwtAlgorithm, JwtConfig, JwtKeyConfig, JwtKeyMaterial};
pub use password::{PasswordVerifier, PasswordVerifyError};
pub use plugin::{AuthCapability, AuthPlugin};

pub use argon2;
pub use jsonwebtoken;

#[cfg(test)]
mod tests;
