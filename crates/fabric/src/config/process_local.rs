use super::section::{FabricSection, Seeds};
use super::ConfigError;
use kxed_core::ProcessLocalSurface;

/// `fabric.allow_process_local`：运维承认 N>1 下按进程分裂的实现面，列表或逗号分隔文本都可；
/// 未知名字 fail-closed，拼错的承认不会被静默忽略。
pub fn allowed_process_local(
    repository: &kxed_core::ConfigRepository,
) -> Result<Vec<ProcessLocalSurface>, ConfigError> {
    parse(&repository.section::<FabricSection>()?.allow_process_local)
}

pub(super) fn parse(names: &Seeds) -> Result<Vec<ProcessLocalSurface>, ConfigError> {
    let Some(text) = names.as_text() else {
        return Ok(Vec::new());
    };
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            ProcessLocalSurface::parse(name).ok_or_else(|| {
                let known: Vec<_> = ProcessLocalSurface::ALL.map(ProcessLocalSurface::name).into();
                ConfigError::Invalid(format!(
                    "fabric.allow_process_local contains unknown surface {name:?}; expected one of {}",
                    known.join(", ")
                ))
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::ConfigLoader;

    fn allowed(value: serde_json::Value) -> Result<Vec<ProcessLocalSurface>, ConfigError> {
        let repository = ConfigLoader::testing()
            .with_override("fabric.allow_process_local", value)?
            .load()?;
        allowed_process_local(&repository)
    }

    #[test]
    fn lists_and_comma_separated_text_name_the_same_surfaces() {
        let expected = vec![
            ProcessLocalSurface::Session,
            ProcessLocalSurface::TaskStorage,
        ];
        assert_eq!(
            allowed(serde_json::json!(["session", "task_storage"])).unwrap(),
            expected
        );
        assert_eq!(
            allowed(serde_json::json!("session, task_storage")).unwrap(),
            expected
        );
        assert!(allowed(serde_json::json!([])).unwrap().is_empty());
    }

    #[test]
    fn an_unknown_surface_fails_closed_and_lists_the_valid_names() {
        let error = allowed(serde_json::json!(["sessions"]))
            .unwrap_err()
            .to_string();
        assert!(error.contains("\"sessions\""), "{error}");
        assert!(
            error.contains("session, cache, rate_limit, task_storage, search"),
            "{error}"
        );
    }
}
