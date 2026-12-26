use super::cachegrind::Counts;
use super::measure::{Run, difference};
use super::*;

fn strings(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_owned()).collect()
}

fn run(ir: f64, i1_misses: f64, requests: u64) -> Run {
    Run {
        counts: Counts { ir, i1_misses },
        requests,
    }
}

#[test]
fn flags_select_the_tree_runs_probes_and_profile_and_anything_else_prints_the_usage() {
    let options = parse(&strings(&[
        "--tree",
        "/x",
        "--runs",
        "3",
        "--only",
        "S3/kxed,S4/kxed",
        "--profile",
        "S3/kxed",
    ]))
    .unwrap();
    assert_eq!(options.tree, Some(PathBuf::from("/x")));
    assert_eq!(options.runs, 3);
    assert_eq!(options.only, strings(&["S3/kxed", "S4/kxed"]));
    assert_eq!(options.profile.as_deref(), Some("S3/kxed"));
    for rejected in [&["--runs", "0"][..], &["--tree"], &["--icount"], &["x"]] {
        assert!(parse(&strings(rejected)).is_err(), "{rejected:?}");
    }
    let error = parse(&strings(&["--bogus"])).unwrap_err().to_string();
    assert!(error.contains(USAGE));
}

#[test]
fn per_request_cost_is_the_window_difference_over_the_extra_requests() {
    let probe = Probe::new("S3", "kxed");
    let per = difference(run(1_000.0, 10.0, 100), run(6_000.0, 60.0, 150), probe).unwrap();
    assert_eq!(
        per,
        PerRequest {
            ir: 100.0,
            i1_misses: 1.0,
            requests: 50
        }
    );
    assert!(difference(run(1.0, 1.0, 100), run(2.0, 2.0, 100), probe).is_err());
}

#[test]
fn net_cost_subtracts_the_raw_control_and_needs_both_sides() {
    let probe = Probe::new("S4", "kxed");
    let per = |ir, i1_misses| PerRequest {
        ir,
        i1_misses,
        requests: 10,
    };
    let measured = [(CONTROL, per(100.0, 2.0)), (probe, per(130.0, 5.0))];
    assert_eq!(net(&measured, probe), Some(per(30.0, 3.0)));
    assert_eq!(net(&measured[1..], probe), None);
}

#[test]
fn median_takes_the_middle_run_of_each_counter() {
    let per = |ir, i1_misses| PerRequest {
        ir,
        i1_misses,
        requests: 9,
    };
    let runs = [per(3.0, 9.0), per(1.0, 7.0), per(2.0, 8.0)];
    assert_eq!(median(&runs), per(2.0, 8.0));
}

#[test]
fn the_worker_job_drives_sixteen_closed_loop_connections_on_the_probe() {
    let job: serde_json::Value =
        serde_json::from_str(&measure::job_json(Probe::new("S4", "plain"), 4_000)).unwrap();
    assert_eq!(job["clients"].as_u64(), Some(16));
    assert!(job["rate"].is_null());
    assert_eq!(
        (job["surface"].as_str(), job["mode"].as_str()),
        (Some("S4"), Some("plain"))
    );
}

#[test]
fn the_s16_probe_is_open_loop_and_the_http_probes_are_closed_loop() {
    let rate = |probe: Probe| {
        serde_json::from_str::<serde_json::Value>(&measure::job_json(probe, 4_000)).unwrap()["rate"]
            .as_f64()
    };
    assert_eq!(
        rate(Probe::new("S16", "kxed").at_rate(S16_RATE)),
        Some(S16_RATE)
    );
    assert_eq!(rate(Probe::new("S3", "kxed")), None);
}

#[test]
fn s9_and_s16_report_the_whole_process_cost_without_a_control() {
    let per = PerRequest {
        ir: 150_000.0,
        i1_misses: 5_000.0,
        requests: 100,
    };
    for surface in ["S9", "S16"] {
        let probe = PROBES
            .iter()
            .find(|probe| probe.surface == surface)
            .unwrap();
        assert_eq!(net(&[(*probe, per)], *probe), Some(per), "{surface}");
    }
}

#[test]
fn a_dispatch_call_is_netted_against_the_tokio_scheduling_control_not_http_raw() {
    let probe = Probe::new("dispatch", "kxed");
    let per = |ir, i1_misses| PerRequest {
        ir,
        i1_misses,
        requests: 10,
    };
    let measured = [
        (CONTROL, per(900.0, 9.0)),
        (DISPATCH_CONTROL, per(100.0, 2.0)),
        (probe, per(130.0, 5.0)),
    ];
    assert_eq!(net(&measured, probe), Some(per(30.0, 3.0)));
    assert!(DISPATCH_CONTROL.is_control() && CONTROL.is_control() && !probe.is_control());
    assert!(DISPATCH_CONTROL.control().is_none());
}

#[test]
fn a_full_run_fails_when_s9_or_dispatch_is_over_its_ceiling() {
    let tree = Tree {
        root: PathBuf::from("/x"),
        volume: String::new(),
        label: "HEAD".to_owned(),
    };
    let per = |ir, i1_misses| PerRequest {
        ir,
        i1_misses,
        requests: 1,
    };
    let probe = |name: &str| *PROBES.iter().find(|p| p.name() == name).unwrap();
    let s9 = probe("S9/kxed");
    assert!(report(&tree, &[(s9, per(39_500.0, 2_500.0))], true).is_ok());
    for over in [per(39_501.0, 2_500.0), per(39_500.0, 2_501.0)] {
        let error = report(&tree, &[(s9, over)], true).unwrap_err().to_string();
        assert!(error.contains("S9/kxed"), "{error}");
    }
    let measured = [
        (DISPATCH_CONTROL, per(10_000.0, 200.0)),
        (probe("dispatch/kxed"), per(14_401.0, 400.0)),
    ];
    let error = report(&tree, &measured, true).unwrap_err().to_string();
    assert!(error.contains("dispatch/kxed"), "{error}");
}

#[test]
fn every_judged_probe_has_a_ceiling_and_every_ceiling_names_a_probe() {
    for probe in PROBES.iter().filter(|probe| !probe.is_control()) {
        let name = probe.name();
        assert!(ICOUNT_CEILINGS.iter().any(|c| c.0 == name), "{name}");
    }
    for (name, ..) in ICOUNT_CEILINGS {
        assert!(PROBES.iter().any(|probe| probe.name() == *name), "{name}");
    }
}

#[test]
fn the_dispatch_worker_script_resets_runs_every_batch_and_stops() {
    let script = dispatch::commands("dispatch", 3);
    let lines: Vec<&str> = script.lines().collect();
    assert_eq!(
        (lines.first(), lines.last()),
        (Some(&"\"Reset\""), Some(&"\"Stop\""))
    );
    assert_eq!(lines.len(), 5);
    let second: serde_json::Value = serde_json::from_str(lines[2]).unwrap();
    let run = &second["Run"];
    assert_eq!(run["mode"].as_str(), Some("dispatch"));
    assert_eq!(run["compute"].as_bool(), Some(false));
    assert_eq!(
        (run["first"].as_u64(), run["count"].as_u64()),
        (Some(16_000), Some(16_000))
    );
}
