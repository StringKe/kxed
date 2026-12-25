use super::{judge, judged, plan};
use crate::support::evidence::Verdict;

fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_owned).collect()
}

#[test]
fn benchmark_output_read_errors_are_not_a_successful_capture() {
    let malformed = b"\xff\nFAIL x\n";
    let error = super::capture_lines(malformed.as_slice(), |_| {}).unwrap_err();
    assert_eq!(
        error.downcast_ref::<std::io::Error>().unwrap().kind(),
        std::io::ErrorKind::InvalidData
    );
    let mut emitted = Vec::new();
    let captured =
        super::capture_lines(b"PASS x\n".as_slice(), |line| emitted.push(line.to_owned())).unwrap();
    assert_eq!(captured, ["PASS x"]);
    assert_eq!(emitted, captured);
}

#[test]
fn the_bench_phase_runs_the_absolute_gates_and_three_saturate_rounds() {
    let plan = plan();
    let names: Vec<&str> = plan.iter().map(|bench| bench.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "kxed-gates",
            "kxed-fabric-orchestrator N=10",
            "kxed-surfaces N=1",
            "kxed-saturate run 1",
            "kxed-saturate run 2",
            "kxed-saturate run 3"
        ]
    );
    assert_eq!(
        plan[1].replay(),
        "KXED_BENCH_FABRIC_N=10 ./target/release/kxed-fabric-orchestrator"
    );
    assert_eq!(
        plan[3].replay(),
        "./target/release/kxed-saturate L17 L49-search"
    );
    assert!(
        plan[2].replay().contains("KXED_BENCH_SURFACES_N=1 "),
        "{}",
        plan[2].replay()
    );
}

#[test]
fn a_bench_passes_only_with_its_marker_and_a_zero_exit() {
    let orchestrator = &plan()[1];
    let passed = lines("noise\nO6 22ms\nORCH PASS\n");
    let (verdict, detail, kept) = judge(orchestrator, Ok((true, passed.clone())));
    assert_eq!((verdict, detail.as_str()), (Verdict::Pass, "ORCH PASS"));
    assert_eq!(kept, ["O6 22ms", "ORCH PASS"]);
    let (verdict, detail, _) = judge(orchestrator, Ok((false, passed)));
    assert_eq!(verdict, Verdict::Fail);
    assert_eq!(detail, "exited non-zero without ORCH PASS");
    let failed = lines("O1 2500ms\nFAIL O1 2500ms > 2000ms\n");
    let (verdict, detail, kept) = judge(orchestrator, Ok((false, failed)));
    assert_eq!(
        (verdict, detail.as_str()),
        (Verdict::Fail, "FAIL O1 2500ms > 2000ms")
    );
    assert_eq!(kept.len(), 2);
    let saturate = &plan()[3];
    let unknown = lines("SAT L17 UNKNOWN setup: no fd count\n");
    let (verdict, detail, _) = judge(saturate, Ok((false, unknown)));
    assert_eq!(
        (verdict, detail.as_str()),
        (Verdict::Fail, "SAT L17 UNKNOWN setup: no fd count")
    );
    let (verdict, _, _) = judge(saturate, Err(anyhow::anyhow!("could not run")));
    assert_eq!(verdict, Verdict::Fail);
}

#[test]
fn surfaces_floors_left_undecided_on_this_host_add_an_unknown_row_instead_of_passing() {
    let surfaces = &plan()[2];
    let output = lines(
        "SURFACE_SUMMARY S4 ok\nSURFACE_THRESHOLD S4 N1 UNKNOWN\nSURFACES THRESHOLDS UNKNOWN\nSURFACES PASS\n",
    );
    let (steps, kept) = judged(surfaces, Ok((true, output)), 12.0);
    let rows: Vec<(&str, Verdict)> = steps
        .iter()
        .map(|step| (step.name.as_str(), step.verdict))
        .collect();
    assert_eq!(
        rows,
        [
            ("kxed-surfaces N=1", Verdict::Pass),
            ("kxed-surfaces N=1 floors", Verdict::Unknown)
        ]
    );
    assert_eq!(steps[0].detail, "SURFACES PASS");
    assert!(
        steps[1].detail.contains("AWS reference profile"),
        "{}",
        steps[1].detail
    );
    assert_eq!(steps[1].command, surfaces.replay());
    assert!(
        kept.iter()
            .any(|line| line == "SURFACES THRESHOLDS UNKNOWN")
    );
    assert!(
        kept.iter()
            .any(|line| line.starts_with("SURFACE_THRESHOLD "))
    );

    let decided = lines("SURFACE_SUMMARY S4 ok\nSURFACES PASS\n");
    let (steps, _) = judged(surfaces, Ok((true, decided)), 12.0);
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0].verdict, Verdict::Pass);

    let failed = lines("SURFACE_FAIL S4 overload\nSURFACES THRESHOLDS UNKNOWN\n");
    let (steps, _) = judged(surfaces, Ok((false, failed)), 12.0);
    let verdicts: Vec<Verdict> = steps.iter().map(|step| step.verdict).collect();
    assert_eq!(verdicts, [Verdict::Fail, Verdict::Unknown]);

    let orchestrator = &plan()[1];
    let (steps, _) = judged(
        orchestrator,
        Ok((true, lines("SURFACES THRESHOLDS UNKNOWN\nORCH PASS\n"))),
        1.0,
    );
    assert_eq!(steps.len(), 1);
}
