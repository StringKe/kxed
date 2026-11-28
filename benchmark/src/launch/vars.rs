use std::path::PathBuf;

pub(super) fn optional(name: &str) -> Result<Option<String>, String> {
    match std::env::var(name) {
        Ok(value) if value.trim().is_empty() => Err(format!("{name} must not be empty")),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} is not UTF-8")),
    }
}

pub(super) fn required(name: &str) -> Result<String, String> {
    let launcher = std::env::var("KXED_BENCH_LAUNCHER").unwrap_or_default();
    optional(name)?.ok_or_else(|| format!("{launcher} launcher requires {name}"))
}

pub(super) fn absolute(name: &str, value: String) -> Result<PathBuf, String> {
    let path = PathBuf::from(value);
    path.is_absolute()
        .then_some(path)
        .ok_or_else(|| format!("{name} must be an absolute path"))
}
