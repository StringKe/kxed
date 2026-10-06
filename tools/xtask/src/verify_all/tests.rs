use super::record::{insert_index, render, Run};
use super::{outcome, phases, require_clean, Options, Phase};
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
            "services-up",
            "rounds",
            "fuzz",
            "reliability"
        ]
    );
    assert_eq!(names(parse(&["--only", "fuzz"]).unwrap()), ["fuzz"]);
    assert_eq!(
        names(parse(&["--skip", "release", "--skip", "reliability"]).unwrap()),
        ["gate", "services-up", "rounds", "fuzz"]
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
    outcome(&pass).unwrap();
    for verdict in [Verdict::Fail, Verdict::Unknown] {
        let results = vec![(
            Phase::Gate,
            vec![record("fmt", Verdict::Pass), record("test", verdict)],
        )];
        let error = outcome(&results).unwrap_err().to_string();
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
    assert_eq!(lines[6], "| [2026-10-06 本机 01234567 verify-all](2026-10-06-01234567-verify-all.md) | `01234567` | verify-all 六阶段：PASS 1，FAIL 0，UNKNOWN 1，SKIP 0；未通过：gate test |");
    assert_eq!(lines[7], "| [old](old.md) | `x` | y |");
    assert_eq!(updated.replace(&format!("{}\n", lines[6]), ""), readme);
    assert_eq!(
        insert_index(&updated, &run).unwrap(),
        updated,
        "a rerun does not add a second row"
    );
    assert!(insert_index("# no table\n", &run).is_err());
}
