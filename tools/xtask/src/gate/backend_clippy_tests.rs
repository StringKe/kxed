use super::backend_clippy::{args, BACKENDS};
use super::steps;
use crate::support;

#[test]
fn backend_clippy_runs_after_both_workspace_clippy_steps_and_before_tests() {
    let names: Vec<&str> = steps::all().iter().map(|step| step.name).collect();
    let index = |name: &str| names.iter().position(|step| *step == name).unwrap();
    assert_eq!(index("clippy-default") + 1, index("clippy-backends"));
    assert_eq!(index("clippy-backends") + 1, index("test-build"));
}

#[test]
fn every_backend_is_linted_alone_with_warnings_denied() {
    let command = args("kxed-plugins", "seaorm-mysql");
    let position = |value: &str| command.iter().position(|arg| arg == value).unwrap();
    assert_eq!(command[0], "clippy");
    assert_eq!(command[position("-p") + 1], "kxed-plugins");
    assert_eq!(command[position("--features") + 1], "seaorm-mysql");
    assert!(command.contains(&"--no-default-features".to_owned()));
    assert!(command.contains(&"--locked".to_owned()));
    assert_eq!(command[position("--")..], ["--", "-D", "warnings"]);
}

#[test]
fn every_listed_backend_is_a_feature_of_the_named_package() {
    let root = support::workspace_root();
    for (dir, package, features) in BACKENDS {
        let text = std::fs::read_to_string(root.join(dir).join("Cargo.toml")).unwrap();
        let manifest: toml::Table = text.parse().unwrap();
        assert_eq!(
            manifest["package"]["name"].as_str(),
            Some(*package),
            "{dir}"
        );
        let declared = manifest["features"].as_table().unwrap();
        for feature in *features {
            assert!(
                declared.contains_key(*feature),
                "{package} has no feature {feature}"
            );
        }
    }
}

/// 本包自己打开外部驱动的 SQL 后端 feature。只转发给别的成员（`<member>/<feature>`、`dep:<member>`）的由被转发的包覆盖。
fn own_sql_backends<'a>(features: &'a toml::Table, members: &[String]) -> Vec<&'a str> {
    let external = |entry: &str| {
        let dependency = match entry.strip_prefix("dep:") {
            Some(name) => Some(name),
            None => entry
                .split_once('/')
                .map(|(name, _)| name.trim_end_matches('?')),
        };
        dependency.is_some_and(|name| !members.iter().any(|member| member == name))
    };
    features
        .iter()
        .filter(|(name, _)| {
            let last = name.rsplit('-').next().unwrap_or_default();
            ["postgres", "mysql", "sqlite"].contains(&last)
        })
        .filter(|(_, entries)| {
            let entries = entries.as_array().map(Vec::as_slice).unwrap_or_default();
            entries.iter().filter_map(toml::Value::as_str).any(external)
        })
        .map(|(name, _)| name.as_str())
        .collect()
}

fn manifest(dir: &str) -> toml::Table {
    let path = support::workspace_root().join(dir).join("Cargo.toml");
    std::fs::read_to_string(path).unwrap().parse().unwrap()
}

#[test]
fn every_member_with_two_or_more_sql_backends_is_linted_per_backend() {
    let workspace = manifest("");
    let dirs: Vec<&str> = workspace["workspace"]["members"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(toml::Value::as_str)
        .collect();
    let manifests: Vec<(&str, toml::Table)> =
        dirs.iter().map(|dir| (*dir, manifest(dir))).collect();
    let names: Vec<String> = manifests
        .iter()
        .filter_map(|(_, manifest)| manifest["package"]["name"].as_str().map(str::to_owned))
        .collect();
    for (member, manifest) in &manifests {
        let Some(features) = manifest.get("features").and_then(toml::Value::as_table) else {
            continue;
        };
        let backends = own_sql_backends(features, &names);
        if backends.len() < 2 {
            continue;
        }
        let listed = BACKENDS.iter().find(|(dir, _, _)| dir == member);
        let Some((_, package, linted)) = listed else {
            panic!("{member} declares the backends {backends:?}; add it to BACKENDS in gate/backend_clippy.rs");
        };
        for backend in backends {
            assert!(
                linted.contains(&backend),
                "{package} declares {backend} but BACKENDS does not lint it alone"
            );
        }
    }
}
