#[cfg(feature = "auth-sqlite")]
mod account_api;
#[cfg(any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")))]
mod accounts;
mod claims;
mod config;
mod crypto;
mod http;
#[cfg(feature = "auth-session")]
mod impersonate;
mod issuers;
mod login_page;
mod metrics;
#[cfg(feature = "auth-session")]
mod observer;
mod password;
mod password_upgrade;
mod passthrough_pat;
mod policy;
mod rate_limit;
mod recent_auth;
mod recent_auth_factors;
#[cfg(feature = "auth-session")]
mod recent_auth_layer;
mod scope;
mod secret;
mod stateful;
mod support;
mod totp_setup;
mod two_factor;
