//! Docker Hub 镜像源前缀：deploy 脚本与 `services` 的 Compose 读同一个 `KXED_SERVICES_REGISTRY`。

use std::process::Command;

pub const VARIABLE: &str = "KXED_SERVICES_REGISTRY";

/// 进程环境里有就用它，没有时读仓库根 `.env`；都没有时不设，脚本回落到 docker.io。
pub fn forward(command: &mut Command) {
    if let Some(registry) = configured() {
        command.env(VARIABLE, registry);
    }
}

/// 取值顺序与 [`forward`] 相同，供 xtask 自己拼镜像引用。
pub fn configured() -> Option<String> {
    let dotenv = std::fs::read_to_string(super::workspace_root().join(".env")).ok();
    let inherited = std::env::var(VARIABLE).ok();
    resolve(inherited.as_deref(), dotenv.as_deref())
}

/// 进程环境优先于 `.env`，与 Docker Compose 的取值顺序一致；空值视为没设。
pub fn resolve(inherited: Option<&str>, dotenv: Option<&str>) -> Option<String> {
    if let Some(value) = inherited {
        return non_blank(value);
    }
    dotenv?
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with('#'))
        .filter_map(|line| line.split_once('='))
        .rfind(|(key, _)| key.trim() == VARIABLE)
        .and_then(|(_, value)| non_blank(value))
}

/// 配了镜像源时把 Docker Hub 引用改写到镜像源，没配时原样返回。
pub fn hub_image(reference: &str) -> String {
    match configured() {
        Some(registry) => mirrored(&registry, reference),
        None => reference.to_owned(),
    }
}

/// 与 `tests/deploy/docker-hub.sh` 相同：官方镜像在 registry 里位于 `library/` 下。
pub fn mirrored(registry: &str, reference: &str) -> String {
    let name = reference.split([':', '@']).next().unwrap_or(reference);
    if name.contains('/') {
        format!("{registry}/{reference}")
    } else {
        format!("{registry}/library/{reference}")
    }
}

fn non_blank(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::resolve;

    #[test]
    fn the_dotenv_value_is_used_when_the_process_has_none() {
        let dotenv = "# c\nA=1\nKXED_SERVICES_REGISTRY = pkg.example.com/hub \n";
        assert_eq!(
            resolve(None, Some(dotenv)).as_deref(),
            Some("pkg.example.com/hub")
        );
        assert_eq!(resolve(None, None), None);
    }

    #[test]
    fn the_process_environment_wins_and_blank_or_commented_values_are_unset() {
        let dotenv = "KXED_SERVICES_REGISTRY=pkg.example.com/hub\n";
        assert_eq!(
            resolve(Some("mirror.example.org"), Some(dotenv)).as_deref(),
            Some("mirror.example.org")
        );
        assert_eq!(resolve(Some(" "), Some(dotenv)), None);
        assert_eq!(resolve(None, Some("KXED_SERVICES_REGISTRY=\n")), None);
        assert_eq!(resolve(None, Some("# KXED_SERVICES_REGISTRY=x\n")), None);
    }
}
