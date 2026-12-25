use super::Floor;
use super::backend::Backend;
use super::plan::{environment, override_yaml};

fn parse(args: &[&str]) -> anyhow::Result<Floor> {
    Floor::parse(args.iter().map(|value| (*value).to_owned()))
}

#[test]
fn every_backend_name_round_trips_and_has_a_distinct_floor_port() {
    let mut ports = Vec::new();
    for backend in Backend::ALL {
        assert_eq!(Backend::parse(backend.label()).unwrap(), backend);
        let (shared, floor, _) = backend.spec().ports;
        assert_eq!(floor, shared + 1000);
        ports.push(floor);
    }
    ports.sort_unstable();
    ports.dedup();
    assert_eq!(ports.len(), Backend::ALL.len());
}

#[test]
fn parse_requires_backend_and_version_and_rejects_unknown_rounds() {
    assert!(parse(&["--backend", "pg"]).is_err());
    assert!(parse(&["--version", "12-alpine"]).is_err());
    assert!(parse(&["--backend", "oracle", "--version", "1"]).is_err());
    assert!(
        parse(&[
            "--backend",
            "pg",
            "--version",
            "12-alpine",
            "--only",
            "task-kv"
        ])
        .is_err()
    );
    let floor = parse(&[
        "--backend",
        "pg",
        "--version",
        "12-alpine",
        "--only",
        "task-sql",
    ])
    .unwrap();
    assert_eq!(floor.rounds().unwrap(), ["task-sql"]);
    let all = parse(&["--backend", "valkey", "--version", "7.2-alpine"]).unwrap();
    assert_eq!(all.rounds().unwrap(), ["task-kv"]);
}

/// `--version` 经 tag 变量交给 compose：每个后端的首个服务的镜像必须读这个变量，没设时取 compose.yaml 里的现版本。
#[test]
fn every_floor_service_image_reads_its_tag_variable() {
    let compose =
        std::fs::read_to_string(crate::support::workspace_root().join("compose.yaml")).unwrap();
    for backend in Backend::ALL {
        let spec = backend.spec();
        let header = format!("\n  {}:\n", spec.services[0]);
        let start = compose
            .find(&header)
            .unwrap_or_else(|| panic!("{header:?} missing"));
        let image = compose[start + header.len()..]
            .lines()
            .find(|line| line.trim_start().starts_with("image:"))
            .unwrap();
        assert!(
            image.contains(&format!("${{{}:-", spec.tag_variable)),
            "{}: {image}",
            backend.label()
        );
    }
}

#[test]
fn override_frees_container_names_and_moves_every_published_port() {
    let yaml = override_yaml(&Backend::Tidb);
    assert_eq!(yaml.matches("container_name: !reset null").count(), 2);
    assert_eq!(yaml.matches("ports: !override").count(), 1);
    assert!(yaml.contains("\"127.0.0.1:26400:4000\""));
}

#[test]
fn environment_repoints_only_the_floor_backend() {
    let env = vec![
        ("A", "postgres://kxed:x@127.0.0.1:25432/db".to_owned()),
        ("B", "mysql://root:x@127.0.0.1:25306/db".to_owned()),
    ];
    let out = environment(&Backend::Pg, env);
    assert_eq!(out[0].1, "postgres://kxed:x@127.0.0.1:26432/db");
    assert_eq!(out[1].1, "mysql://root:x@127.0.0.1:25306/db");
}

#[test]
fn sql_floor_drops_container_steps_and_the_cross_cluster_cases_on_pg() {
    let floor = parse(&["--backend", "pg", "--version", "12-alpine"]).unwrap();
    let steps = floor.steps().unwrap();
    assert!(steps.iter().all(|step| step.program == "cargo"));
    assert!(
        steps[0]
            .args
            .last()
            .unwrap()
            .ends_with("& !test(/^cross_cluster::/)")
    );
    let mysql = parse(&["--backend", "mysql", "--version", "8.0.40"]).unwrap();
    assert!(
        !mysql.steps().unwrap()[0]
            .args
            .last()
            .unwrap()
            .contains("cross_cluster")
    );
}

#[test]
fn kv_floor_skips_the_container_fault_batch() {
    let floor = parse(&["--backend", "redis", "--version", "7.0-alpine"]).unwrap();
    let steps = floor.steps().unwrap();
    assert_eq!(steps.len(), 2);
    assert!(steps[0].args.join(" ").contains("--skip paused::"));
    assert!(steps[1].args.join(" ").contains("control::redis_"));
}

#[test]
fn engine_floor_selects_only_its_own_engine_cases() {
    let floor = parse(&["--backend", "es", "--version", "8.0.0"]).unwrap();
    let steps = floor.steps().unwrap();
    assert_eq!(steps.len(), 1);
    assert!(
        steps[0]
            .args
            .join(" ")
            .contains("--test search_integration elasticsearch -- --include-ignored")
    );
}
