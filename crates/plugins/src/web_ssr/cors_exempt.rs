use crate::web_ssr::http_assets::looks_like_static_asset;
use kxed_core::is_path_rule;
use std::collections::BTreeSet;
use std::path::Path;

/// `WebSsrPlugin` 在 `build` 阶段发布的静态资源与 PWA 根文件 CORS 豁免清单，由 `SecurityPlugin` 在 `start` 阶段自动合并。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct WebSsrCorsExemptPaths {
    pub(crate) prefixes: Vec<String>,
    pub(crate) exact_paths: Vec<String>,
}

/// 收集挂载点下的默认静态目录、PWA 根文件（`sw.js`、`manifest.webmanifest`）及产物 `web/` 一级静态条目。
pub(crate) fn collect_cors_exempt_paths(
    mount_path: &str,
    dir: Option<&Path>,
) -> WebSsrCorsExemptPaths {
    let mount = mount_path.trim_end_matches('/');
    let mut prefixes = BTreeSet::new();
    let mut exact_paths = BTreeSet::new();

    insert_rule(&mut prefixes, join_mount(mount, "assets"));
    insert_rule(&mut exact_paths, join_mount(mount, "sw.js"));
    insert_rule(&mut exact_paths, join_mount(mount, "manifest.webmanifest"));

    if let Some(web_dir) = dir.map(|root| root.join("web")) {
        if let Ok(entries) = std::fs::read_dir(web_dir) {
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let Some(name) = file_name.to_str() else {
                    continue;
                };
                if name.starts_with('.') {
                    continue;
                }
                let Ok(file_type) = entry.file_type() else {
                    continue;
                };
                if file_type.is_dir() {
                    insert_rule(&mut prefixes, join_mount(mount, name));
                } else if file_type.is_file() && looks_like_static_asset(Path::new(name)) {
                    insert_rule(&mut exact_paths, join_mount(mount, name));
                }
            }
        }
    }

    WebSsrCorsExemptPaths {
        prefixes: prefixes.into_iter().collect(),
        exact_paths: exact_paths.into_iter().collect(),
    }
}

fn join_mount(mount: &str, segment: &str) -> String {
    if mount.is_empty() {
        format!("/{segment}")
    } else {
        format!("{mount}/{segment}")
    }
}

fn insert_rule(set: &mut BTreeSet<String>, path: String) {
    if is_path_rule(&path) && path != "/" {
        set.insert(path);
    }
}
