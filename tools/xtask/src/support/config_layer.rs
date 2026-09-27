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
    use super::shadows_config_base;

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
