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
    let command = args("kxed-plugin-seaorm", "mysql");
    let position = |value: &str| command.iter().position(|arg| arg == value).unwrap();
    assert_eq!(command[0], "clippy");
    assert_eq!(command[position("-p") + 1], "kxed-plugin-seaorm");
    assert_eq!(command[position("--features") + 1], "mysql");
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
