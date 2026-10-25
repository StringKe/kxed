use super::{section_error, validate_header};
use kxed_core::ConfigError;
use serde::Deserialize;

#[derive(Clone, Deserialize)]
#[non_exhaustive]
pub struct SecurityHeadersConfig {
    pub hsts: String,
    pub content_security_policy: String,
    pub x_content_type_options: String,
    pub referrer_policy: String,
}

impl SecurityHeadersConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        validate_header("headers.hsts", &self.hsts)?;
        validate_hsts(&self.hsts)?;
        validate_header(
            "headers.content_security_policy",
            &self.content_security_policy,
        )?;
        if self.content_security_policy.trim().is_empty() {
            return Err(section_error(
                "headers.content_security_policy must not be empty",
            ));
        }
        if !self.x_content_type_options.eq_ignore_ascii_case("nosniff") {
            return Err(section_error(
                "headers.x_content_type_options must be nosniff",
            ));
        }
        validate_header(
            "headers.x_content_type_options",
            &self.x_content_type_options,
        )?;
        validate_referrer_policy(&self.referrer_policy)
    }
}

fn validate_hsts(value: &str) -> Result<(), ConfigError> {
    let max_age = value.split(';').find_map(|directive| {
        let directive = directive.trim().to_ascii_lowercase();
        directive
            .strip_prefix("max-age=")
            .and_then(|seconds| seconds.parse::<u64>().ok())
    });
    if max_age.is_some_and(|seconds| seconds > 0) {
        Ok(())
    } else {
        Err(section_error(
            "headers.hsts must contain a positive max-age directive",
        ))
    }
}

fn validate_referrer_policy(value: &str) -> Result<(), ConfigError> {
    const ALLOWED: [&str; 8] = [
        "no-referrer",
        "no-referrer-when-downgrade",
        "origin",
        "origin-when-cross-origin",
        "same-origin",
        "strict-origin",
        "strict-origin-when-cross-origin",
        "unsafe-url",
    ];
    if ALLOWED.contains(&value) {
        validate_header("headers.referrer_policy", value)
    } else {
        Err(section_error("headers.referrer_policy is unsupported"))
    }
}
