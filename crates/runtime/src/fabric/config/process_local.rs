use super::section::{FabricConfig, Seeds};
use super::FabricConfigError;
use kxed_core::ProcessLocalSurface;

/// `fabric.allow_process_local`：运维承认 N>1 下按进程分裂的实现面，列表或逗号分隔文本都可；
/// 未知名字 fail-closed，拼错的承认不会被静默忽略。
pub fn allowed_process_local(
    repository: &kxed_core::ConfigRepository,
) -> Result<Vec<ProcessLocalSurface>, FabricConfigError> {
    parse(&repository.config::<FabricConfig>()?.allow_process_local)
}

/// 部署配置是否按多进程写：`fabric.seeds` 非空、开启了 `fabric.discovery.mode`，或 `fabric.placement` 的 `expected_nodes`、`quorum` 大于 1。
/// 命令进程启动前会改写这些键，进程内维护文件这类只对单进程成立的写法要在改写前按这里判定。
pub fn configures_cluster(
    repository: &kxed_core::ConfigRepository,
) -> Result<bool, kxed_core::ConfigError> {
    let section = repository.config::<FabricConfig>()?;
    let sized = |nodes: Option<u16>| nodes.is_some_and(|nodes| nodes > 1);
    let has_seeds = super::seed::parse_seed_list(section.seeds.as_text()).map_or_else(
        |_| section.seeds.as_text().is_some(),
        |seeds| !seeds.is_empty(),
    );
    let discovering = match super::discovery::parse_discovery_mode(
        section.discovery.mode.as_deref(),
        has_seeds,
    ) {
        Ok(mode) => mode.is_enabled(),
        Err(_) => section
            .discovery
            .mode
            .as_deref()
            .map(str::trim)
            .is_some_and(|mode| !mode.is_empty() && !mode.eq_ignore_ascii_case("none")),
    };
    Ok(has_seeds
        || discovering
        || sized(section.placement.expected_nodes)
        || sized(section.placement.quorum))
}

pub(super) fn parse(names: &Seeds) -> Result<Vec<ProcessLocalSurface>, FabricConfigError> {
    let Some(text) = names.as_text() else {
        return Ok(Vec::new());
    };
    text.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            ProcessLocalSurface::parse(name).ok_or_else(|| {
                let known: Vec<_> = ProcessLocalSurface::ALL.map(ProcessLocalSurface::name).into();
                FabricConfigError::Invalid(format!(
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

    fn allowed(value: serde_json::Value) -> Result<Vec<ProcessLocalSurface>, FabricConfigError> {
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
    fn seeds_or_a_declared_size_above_one_configure_a_cluster() {
        let configured = |key: &str, value: serde_json::Value| {
            let repository = ConfigLoader::testing()
                .with_override(key, value)
                .unwrap()
                .load()
                .unwrap();
            configures_cluster(&repository).unwrap()
        };
        let single = ConfigLoader::testing().load().unwrap();
        assert!(!configures_cluster(&single).unwrap());
        assert!(configured(
            "fabric.seeds",
            serde_json::json!(["10.0.0.2:7946"])
        ));
        assert!(configured(
            "fabric.seeds",
            serde_json::json!("10.0.0.2:7946")
        ));
        assert!(!configured("fabric.seeds", serde_json::json!("")));
        assert!(configured(
            "fabric.placement.expected_nodes",
            serde_json::json!(3)
        ));
        assert!(configured("fabric.placement.quorum", serde_json::json!(2)));
        assert!(!configured(
            "fabric.placement.expected_nodes",
            serde_json::json!(1)
        ));
        assert!(!configured(
            "fabric.discovery.mode",
            serde_json::json!("none")
        ));
        assert!(!configured("fabric.discovery.mode", serde_json::json!("")));
        assert!(configured(
            "fabric.discovery.mode",
            serde_json::json!("seeds")
        ));
        assert!(configured(
            "fabric.discovery.mode",
            serde_json::json!("multicast")
        ));
        assert!(configured(
            "fabric.discovery.mode",
            serde_json::json!("storage")
        ));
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
