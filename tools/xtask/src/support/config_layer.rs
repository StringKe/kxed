/// secret 只叠加在 image 的 `/etc/kxed` 基础层上；改 `KXED_CONFIG_DIR` 或挂载覆盖基础层路径都会丢弃基础层取值。
pub const SECRET_DIR: &str = "/etc/kxed/environments/production";
const BASE_DIR: &str = "/etc/kxed";

/// 挂载目标是基础层或其上级目录时整体遮蔽基础层；落在基础层内、生产 overlay 目录之外时逐文件替换基础文件。
pub fn shadows_config_base(target: &str) -> bool {
    let path = &normalized(target);
    let ancestor = path.is_empty() || SECRET_DIR.starts_with(&format!("{path}/"));
    let inside_overlay = path == SECRET_DIR || path.starts_with(&format!("{SECRET_DIR}/"));
    let inside_base = path.starts_with(&format!("{BASE_DIR}/"));
    ancestor || (inside_base && !inside_overlay)
}

/// 部署文件随仓库提交，这些密钥的取值只能由运行者环境或部署平台的 secret 在运行时注入。
pub const RUNTIME_SECRETS: [&str; 4] = [
    "KXED_CREDENTIALS_KEY",
    "KXED__AUTH__JWT__SECRET",
    "KXED__APP__KEY",
    "KXED__SESSION__COOKIE__PROTECTION__KEY",
];
/// Fabric 共享密钥只经挂载的 `fabric.toml` 提供，部署文件的环境变量里不能出现。
pub const MESH_SECRETS: [&str; 2] = ["KXED__FABRIC__PSK", "KXED__FABRIC__PSK_ACCEPT"];

/// N>1 进程承认按进程分裂的实现面；取值与 `kxed_fabric::allowed_process_local` 相同，未知名字启动失败。
pub const PROCESS_LOCAL_KEY: &str = "KXED__FABRIC__ALLOW_PROCESS_LOCAL";
const PROCESS_LOCAL_SURFACES: [&str; 7] = [
    "session",
    "cache",
    "rate_limit",
    "task_storage",
    "search",
    "auth",
    "object_store",
];
/// 不配 Redis 的 full-backend 多进程运行时，Cache、Session 与限流都落到进程内实现。
pub const FULL_BACKEND_PROCESS_LOCAL: &str = "cache,session,rate_limit";

/// 逗号文本拆成去重后的名字；空串是「一个都不承认」的显式取值。
pub fn process_local_surfaces(value: &str) -> Result<std::collections::BTreeSet<&str>, String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            if PROCESS_LOCAL_SURFACES.contains(&name) {
                Ok(name)
            } else {
                Err(format!(
                    "{PROCESS_LOCAL_KEY} names unknown surface {name:?}; expected one of {}",
                    PROCESS_LOCAL_SURFACES.join(", ")
                ))
            }
        })
        .collect()
}

/// 容器按规范化后的路径挂载，比较前折叠 `.`、`..` 与重复斜杠；根目录得到空串。
fn normalized(target: &str) -> String {
    let mut parts = Vec::new();
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.iter().map(|part| format!("/{part}")).collect()
}

#[cfg(test)]
mod tests {
    use super::{process_local_surfaces, shadows_config_base};

    #[test]
    fn process_local_surfaces_accept_known_names_and_name_the_choices_otherwise() {
        let names = process_local_surfaces("cache, session,rate_limit,cache").unwrap();
        assert_eq!(
            names.into_iter().collect::<Vec<_>>(),
            ["cache", "rate_limit", "session"]
        );
        assert!(process_local_surfaces("").unwrap().is_empty());
        assert!(process_local_surfaces("auth").unwrap().contains("auth"));
        let error = process_local_surfaces("cache,sessions").unwrap_err();
        assert!(
            error.contains("\"sessions\"") && error.contains("task_storage"),
            "{error}"
        );
    }

    #[test]
    fn only_the_production_overlay_leaves_the_base_layer_intact() {
        for kept in [
            "/etc/kxed/environments/production",
            "/etc/kxed/environments/production/",
            "/etc/kxed/environments/production/session.toml",
            "/etc/kxed/./environments//production",
            "/etc/kxed/environments/staging/../production/session.toml",
            "/var/lib/kxed",
            "/etc/kxed-other",
            "/run/secrets/session",
        ] {
            assert!(!shadows_config_base(kept), "{kept}");
        }
        for shadow in [
            "/",
            "/etc",
            "/etc/kxed",
            "/etc/kxed/",
            "/etc/kxed/environments",
            "/etc/kxed/session.toml",
            "/etc/kxed/environments/staging.toml",
            "/etc/kxed/environments/production-extra",
            "//etc//kxed",
            "/etc/kxed/environments/production/../session.toml",
            "/etc/kxed/environments/production/..",
            "/var/lib/../../etc/kxed/session.toml",
        ] {
            assert!(shadows_config_base(shadow), "{shadow}");
        }
    }
}
