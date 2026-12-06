use super::config::{
    section_error, GuardPathConfig, PasswordConfig, MAX_ARGON2_CONCURRENCY, MAX_ARGON2_MEMORY_KIB,
    MAX_ARGON2_TOTAL_MEMORY_KIB, MAX_ARGON2_TOTAL_WORK_KIB_PASSES, MAX_PATH_RULES,
};
use kxed_core::{is_path_rule, ConfigError};
use std::collections::HashSet;

pub(super) fn validate_guard_paths(rules: &[GuardPathConfig]) -> Result<(), ConfigError> {
    if rules.len() > MAX_PATH_RULES {
        return Err(section_error("auth.guard_paths exceed 64 entries"));
    }
    let mut seen = HashSet::new();
    for rule in rules {
        if !is_path_rule(&rule.prefix) || !seen.insert(rule.prefix.as_str()) {
            return Err(section_error(
                "auth.guard_paths prefixes must be unique path rules accepted by kxed_core::is_path_rule: decoded absolute paths of at most 512 bytes without trailing `/`, `?`, `#`, control characters, %XX escapes, or empty, `.` or `..` segments; a decoded path that still contains `?`, `#` or %XX needs a rule on its parent prefix",
            ));
        }
    }
    Ok(())
}

fn check_range<T: PartialOrd>(
    val: T,
    range: std::ops::RangeInclusive<T>,
    name: &str,
) -> Result<(), ConfigError> {
    range
        .contains(&val)
        .then_some(())
        .ok_or_else(|| section_error(format!("password.{name} is out of range")))
}

impl PasswordConfig {
    pub(super) fn validate(&self) -> Result<(), ConfigError> {
        if !(1..=MAX_ARGON2_CONCURRENCY).contains(&self.max_concurrency) {
            return Err(section_error(
                "password.max_concurrency must be between 1 and 32",
            ));
        }
        check_range(self.max_password_bytes, 1..=16_384, "max_password_bytes")?;
        check_range(self.max_hash_bytes, 64..=16_384, "max_hash_bytes")?;
        check_range(
            self.max_memory_kib,
            8..=MAX_ARGON2_MEMORY_KIB,
            "max_memory_kib",
        )?;
        check_range(self.max_iterations, 1..=64, "max_iterations")?;
        check_range(self.max_parallelism, 1..=32, "max_parallelism")?;
        let hash_ok = (1..=self.max_parallelism).contains(&self.hash_parallelism)
            && (8 * self.hash_parallelism..=self.max_memory_kib).contains(&self.hash_memory_kib)
            && (1..=self.max_iterations).contains(&self.hash_iterations);
        if !hash_ok {
            return Err(section_error(
                "password.hash_memory_kib, hash_iterations and hash_parallelism must stay within the max_* verification limits, with at least 8 KiB per lane",
            ));
        }
        let total_memory = (self.max_concurrency as u64) * u64::from(self.max_memory_kib);
        if total_memory > MAX_ARGON2_TOTAL_MEMORY_KIB {
            return Err(section_error(
                "password concurrency and memory limits exceed the 512 MiB budget",
            ));
        }
        if total_memory * u64::from(self.max_iterations) > MAX_ARGON2_TOTAL_WORK_KIB_PASSES {
            return Err(section_error(
                "password concurrency, memory, and iteration limits exceed the work budget",
            ));
        }
        Ok(())
    }
}

pub(super) fn validate_paths(
    anonymous: &[String],
    required: &[String],
    passthrough: &[String],
) -> Result<(), ConfigError> {
    let total = anonymous
        .len()
        .saturating_add(required.len())
        .saturating_add(passthrough.len());
    if total > MAX_PATH_RULES {
        return Err(section_error("authentication path rules exceed 64 entries"));
    }
    let mut seen = HashSet::new();
    for path in anonymous.iter().chain(required).chain(passthrough) {
        if !is_path_rule(path) {
            return Err(section_error(
                "authentication paths must be path rules accepted by kxed_core::is_path_rule: decoded absolute paths of at most 512 bytes without trailing `/`, `?`, `#`, control characters, %XX escapes, or empty, `.` or `..` segments; a decoded path that still contains `?`, `#` or %XX needs a rule on its parent prefix",
            ));
        }
        if !seen.insert(path) {
            return Err(section_error(
                "authentication path rules contain a duplicate",
            ));
        }
    }
    Ok(())
}
