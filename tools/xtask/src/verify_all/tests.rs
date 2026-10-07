use super::record::{insert_index, render, Run};
use super::{deploy, initial_results, outcome, phases, require_clean, Options, Phase};
use crate::services::{Kv, Sql, Target, S3};
use crate::support::evidence::{StepRecord, Verdict};

fn parse(args: &[&str]) -> anyhow::Result<Options> {
    Options::parse(
        &args
            .iter()
            .map(|value| (*value).to_owned())
            .collect::<Vec<_>>(),
    )
}

fn record(name: &str, verdict: Verdict) -> StepRecord {
    StepRecord {
        name: name.into(),
        verdict,
        seconds: 1.0,
        detail: if verdict == Verdict::Pass {
            String::new()
        } else {
            "exit | status 1".into()
        },
        command: format!("cargo xtask gate --only {name}"),
    }
}

fn run(results: Vec<(Phase, Vec<StepRecord>)>) -> Run {
    Run {
        date: "2026-10-06".into(),
        revision: "0123456789abcdef0123456789abcdef01234567".into(),
        dirty: false,
        seconds: 61.0,
        command: "cargo xtask verify-all --only gate".into(),
        tools: vec![("rustc".into(), "rustc 1.98.1".into())],
        images: vec![("kxed-test-netfilter:local".into(), "sha256:abc".into())],
        scope: Phase::ALL.to_vec(),
        pending: Vec::new(),
        results,
    }
}

#[test]
fn phases_run_in_the_fixed_order_and_only_or_skip_narrow_them() {
    let names = |options: Options| {
        options
            .phases
            .iter()
            .map(|phase| phase.name())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(parse(&[]).unwrap()),
        [
            "gate",
            "release",
            "deploy",
            "services-up",
            "rounds",
            "fuzz",
            "reliability"
        ]
    );
    assert_eq!(names(parse(&["--only", "fuzz"]).unwrap()), ["fuzz"]);
    assert_eq!(
        names(parse(&["--skip", "release", "--skip", "reliability"]).unwrap()),
        ["gate", "deploy", "services-up", "rounds", "fuzz"]
    );
    for invalid in [
        &["--only", "gate", "--skip", "fuzz"][..],
        &["--only", "gate", "--only", "fuzz"],
        &["--skip", "lint"],
        &["--fuzz-seconds", "0"],
        &["--sql", "sqlite"],
        &["--kv"],
        &["--release"],
    ] {
        assert!(parse(invalid).is_err(), "{invalid:?}");
    }
    let every = Phase::ALL
        .map(Phase::name)
        .map(|name| ["--skip", name])
        .concat();
    assert!(
        parse(&every).is_err(),
        "skipping every phase leaves nothing to record"
    );
}

#[test]
fn backends_and_fuzz_time_default_to_the_full_matrix_and_accept_comma_lists() {
    let defaults = parse(&[]).unwrap();
    assert_eq!(defaults.sql, [Sql::Pg, Sql::Mysql, Sql::Tidb]);
    assert_eq!(defaults.kv, [Kv::Redis, Kv::Valkey]);
    assert!(!defaults.allow_dirty);
    let narrowed = parse(&[
        "--sql",
        "pg,mysql,pg",
        "--kv",
        "valkey",
        "--fuzz-seconds",
        "5",
        "--allow-dirty",
    ])
    .unwrap();
    assert_eq!(narrowed.sql, [Sql::Pg, Sql::Mysql]);
    assert_eq!(narrowed.fuzz_seconds, 5);
    assert!(narrowed.allow_dirty);
    assert_eq!(
        phases::targets(&narrowed),
        [
            Target::Sql(Sql::Pg),
            Target::Sql(Sql::Mysql),
            Target::Kv(Kv::Valkey),
            Target::S3(S3::Rustfs)
        ]
    );
}

#[test]
fn services_up_starts_the_search_engines_and_adds_tidb_only_when_chosen() {
    let up = |args: &[&str]| {
        phases::services_up_commands(&parse(args).unwrap())
            .into_iter()
            .find(|(name, _)| *name == "services")
            .unwrap()
            .1
            .join(" ")
    };
    let full = up(&[]);
    assert!(full.contains("--profile search"), "{full}");
    for service in ["opensearch", "meili", "tidb"] {
        assert!(full.contains(service), "{full}");
    }
    let narrowed = up(&["--sql", "pg"]);
    assert!(narrowed.contains("elasticsearch"), "{narrowed}");
    assert!(!narrowed.contains("tidb"), "{narrowed}");
}

#[test]
fn rounds_stop_the_services_that_services_up_started() {
    let options = parse(&["--sql", "pg"]).unwrap();
    let (_, stop) = &phases::services_stop_commands(&options)[0];
    let stop = stop.join(" ");
    assert!(
        stop.contains(" stop ") && stop.contains("opensearch") && stop.contains("pg"),
        "{stop}"
    );
    assert!(!stop.contains("tidb") && !stop.contains("down"), "{stop}");
}

#[test]
fn a_dirty_tree_is_refused_unless_allowed() {
    require_clean("", false).unwrap();
    let error = require_clean(" M Cargo.toml\n", false)
        .unwrap_err()
        .to_string();
    assert!(
        error.contains("--allow-dirty") && error.contains("Cargo.toml"),
        "{error}"
    );
    require_clean(" M Cargo.toml\n", true).unwrap();
}

#[test]
fn any_fail_or_unknown_makes_the_exit_non_zero_while_skip_does_not() {
    let pass = vec![
        (Phase::Gate, vec![record("fmt", Verdict::Pass)]),
        (Phase::Fuzz, vec![record("fuzz", Verdict::Skip)]),
    ];
    outcome(&run(pass)).unwrap();
    for verdict in [Verdict::Fail, Verdict::Unknown] {
        let results = vec![(
            Phase::Gate,
            vec![record("fmt", Verdict::Pass), record("test", verdict)],
        )];
        let error = outcome(&run(results)).unwrap_err().to_string();
        assert!(
            error.contains("FAIL") && error.contains("UNKNOWN"),
            "{error}"
        );
    }
}

#[test]
fn the_record_lists_tools_images_and_every_step_with_its_replay_command() {
    let record = render(&run(vec![
        (
            Phase::Gate,
            vec![record("fmt", Verdict::Pass), record("test", Verdict::Fail)],
        ),
        (Phase::Release, vec![record("release", Verdict::Skip)]),
    ]));
    assert!(
        record.starts_with("# 2026-10-06 本机 01234567 verify-all\n"),
        "{record}"
    );
    assert!(
        record.contains("| 代码身份 | `0123456789abcdef0123456789abcdef01234567` |"),
        "{record}"
    );
    assert!(
        record.contains("| 结论 | PASS 1，FAIL 1，UNKNOWN 0，SKIP 1 |"),
        "{record}"
    );
    assert!(record.contains("| rustc | rustc 1.98.1 |"), "{record}");
    assert!(
        record.contains("| `kxed-test-netfilter:local` | `sha256:abc` |"),
        "{record}"
    );
    assert!(
        record.contains("\n## gate\n") && record.contains("\n## release\n"),
        "{record}"
    );
    assert!(
        record
            .contains("| FAIL | test | 1s | exit \\| status 1 | `cargo xtask gate --only test` |"),
        "{record}"
    );
}

#[test]
fn the_index_gets_one_row_after_the_table_header_and_nothing_else_changes() {
    let readme = "# 验收记录\n\n说明。\n\n| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n| [old](old.md) | `x` | y |\n";
    let run = run(vec![(
        Phase::Gate,
        vec![
            record("fmt", Verdict::Pass),
            record("test", Verdict::Unknown),
        ],
    )]);
    let updated = insert_index(readme, &run).unwrap();
    let lines: Vec<&str> = updated.lines().collect();
    assert_eq!(lines[6], "| [2026-10-06 本机 01234567 verify-all](2026-10-06-01234567-verify-all.md) | `01234567` | verify-all 完整运行：PASS 1，FAIL 0，UNKNOWN 1，SKIP 0；未通过：gate test |");
    assert_eq!(lines[7], "| [old](old.md) | `x` | y |");
    assert_eq!(updated.replace(&format!("{}\n", lines[6]), ""), readme);
    assert_eq!(
        insert_index(&updated, &run).unwrap(),
        updated,
        "a rerun does not add a second row"
    );
    assert!(insert_index("# no table\n", &run).is_err());
}

#[test]
fn a_partial_run_is_named_and_concluded_as_partial_and_never_as_a_full_pass() {
    let mut results = initial_results(&[Phase::Gate]);
    results[0].1 = vec![record("fmt", Verdict::Pass)];
    let mut partial = run(results);
    partial.scope = vec![Phase::Gate];
    assert_eq!(
        partial.file_name(),
        "2026-10-06-01234567-verify-all-gate.md"
    );
    let rendered = render(&partial);
    assert!(rendered.contains("| 结论 | 局部运行（只含 gate，其余阶段 SKIP，不是完整 verify-all）：PASS 1，FAIL 0，UNKNOWN 0，SKIP 6 |"), "{rendered}");
    outcome(&partial).unwrap();
    let readme = "| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n";
    let row = insert_index(readme, &partial).unwrap();
    assert!(row.contains("verify-all 局部运行（只含 gate"), "{row}");
    assert!(!row.contains("完整运行"), "{row}");
    assert_eq!(
        run(Vec::new()).file_name(),
        "2026-10-06-01234567-verify-all.md"
    );
}

#[test]
fn an_interrupted_run_keeps_finished_phases_and_marks_the_rest_unknown_until_they_finish() {
    let mut results = initial_results(&Phase::ALL);
    results[0].1 = vec![record("fmt", Verdict::Pass)];
    let mut interrupted = run(results);
    interrupted.pending = Phase::ALL[1..].to_vec();
    let rendered = render(&interrupted);
    assert!(rendered.contains("| 结论 | 未完成（release、deploy、services-up、rounds、fuzz、reliability 尚未结束，记为 UNKNOWN）；PASS 1，FAIL 0，UNKNOWN 6，SKIP 0 |"), "{rendered}");
    assert!(rendered.contains("| PASS | fmt | 1s |"), "{rendered}");
    assert!(rendered.contains("| UNKNOWN | rounds | 0s | not finished: the phase had not completed when this record was written | `cargo xtask verify-all --only rounds` |"), "{rendered}");
    assert!(outcome(&interrupted).is_err());
    let readme =
        "| 日期 | 代码身份 | 覆盖范围 |\n| --- | --- | --- |\n| [old](old.md) | `x` | y |\n";
    let first = insert_index(readme, &interrupted).unwrap();
    assert!(first.contains("未完成（release"), "{first}");
    let finished = run(Phase::ALL
        .map(|phase| (phase, vec![record(phase.name(), Verdict::Pass)]))
        .to_vec());
    let updated = insert_index(&first, &finished).unwrap();
    assert_eq!(updated.lines().count(), first.lines().count(), "{updated}");
    assert!(
        updated.contains("verify-all 完整运行：PASS 7，FAIL 0，UNKNOWN 0，SKIP 0 |"),
        "{updated}"
    );
    assert!(!updated.contains("未完成"), "{updated}");
}

#[test]
fn deploy_runs_every_compose_topology_and_both_standalone_smokes_on_a_head_image() {
    let smokes = deploy::smokes();
    let names: Vec<&str> = smokes.iter().map(|smoke| smoke.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "compose-n1",
            "compose-nginx",
            "compose-caddy",
            "compose-split",
            "compose-full-stack",
            "container",
            "ec2-proxy"
        ]
    );
    assert_eq!(smokes[1].args, ["nginx"]);
    let build = deploy::build_args("0123456789abcdef").join(" ");
    assert!(
        build.contains("--build-arg KXED_REVISION=0123456789abcdef"),
        "{build}"
    );
    assert!(!build.contains("--pull"), "{build}");
    deploy::check_revision("kxed-full-backend:local", "abc", "abc").unwrap();
    let stale = deploy::check_revision("kxed-full-backend:local", "def", "abc")
        .unwrap_err()
        .to_string();
    assert!(
        stale.contains("def") && stale.contains("HEAD abc"),
        "{stale}"
    );
}
