use config::Config;
use serde_json::{Map, Value};

/// `owners` 是 section namespace 与经 `get` 读过的路径；一条路径认领它下面的整棵子树。
pub(super) fn unclaimed(values: &Config, owners: &[&str]) -> Vec<String> {
    let Ok(root) = values.clone().try_deserialize::<Map<String, Value>>() else {
        return Vec::new();
    };
    let mut names = Vec::new();
    collect_unclaimed(owners, "", root, &mut names);
    names.sort();
    names
}

/// 点分 namespace（`plugins.mail`）的上层 key 本身没有 owner，要下探到 owner 或第一个不在任何 owner 路径上的 key。
fn collect_unclaimed(
    owners: &[&str],
    prefix: &str,
    table: Map<String, Value>,
    out: &mut Vec<String>,
) {
    for (name, value) in table {
        let path = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}.{name}")
        };
        if owners.contains(&path.as_str()) {
            continue;
        }
        let encloses_owner = owners.iter().any(|owner| {
            owner
                .strip_prefix(path.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        });
        match value {
            Value::Object(children) if encloses_owner => {
                collect_unclaimed(owners, &path, children, out)
            }
            _ => out.push(path),
        }
    }
}
