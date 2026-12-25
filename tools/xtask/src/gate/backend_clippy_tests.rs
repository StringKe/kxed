use super::backend_clippy::{BACKENDS, args, select_backends};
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
            panic!(
                "{member} declares the backends {backends:?}; add it to BACKENDS in gate/backend_clippy.rs"
            );
        };
        for backend in backends {
            assert!(
                linted.contains(&backend),
                "{package} declares {backend} but BACKENDS does not lint it alone"
            );
        }
    }
}

#[test]
fn select_backends_covers_all_combinations_and_shards_cleanly() {
    let all = select_backends(None).unwrap();
    let total: usize = all.iter().map(|(_, _, features)| features.len()).sum();
    assert_eq!(all.len(), 4);
    assert_eq!(total, 33);
    let plugins = select_backends(Some("kxed-plugins")).unwrap()[0].2;
    for feature in ["rpc-mcp", "batch-ingest", "nsh-sql"] {
        assert!(plugins.contains(&feature), "{feature}");
    }
    assert_eq!(select_backends(Some("   ")).unwrap().len(), 4);

    let mut sharded_total = 0usize;
    for (_, package, expected_features) in BACKENDS {
        let shard = select_backends(Some(package)).unwrap();
        assert_eq!(shard.len(), 1);
        assert_eq!(shard[0].1, *package);
        assert_eq!(shard[0].2, *expected_features);
        sharded_total += shard[0].2.len();
    }
    assert_eq!(sharded_total, total);

    let pair = select_backends(Some("kxed-runtime, kxed-livecell")).unwrap();
    let names: Vec<&str> = pair.iter().map(|(_, pkg, _)| *pkg).collect();
    assert_eq!(names, vec!["kxed-runtime", "kxed-livecell"]);
}

#[test]
fn select_backends_rejects_unknown_empty_or_duplicate_packages() {
    assert!(select_backends(Some("kxed-unknown")).is_err());
    assert!(select_backends(Some("kxed,")).is_err());
    assert!(select_backends(Some("kxed,kxed")).is_err());
}

#[test]
fn ci_fast_workflow_matrix_lists_every_backend_package() {
    let path = support::workspace_root().join(".github/workflows/ci-fast.yml");
    let text = std::fs::read_to_string(&path).unwrap();
    for (_, package, _) in BACKENDS {
        let needle = format!("- {package}");
        assert!(
            text.contains(&needle),
            "ci-fast.yml lint-backends matrix is missing package {package}"
        );
    }
}
