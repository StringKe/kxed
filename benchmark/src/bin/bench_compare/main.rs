//! 离线比较两份基线记录，不启动任何负载；入口是 `cargo xtask bench-compare`。

use kxed_bench::baseline;
use std::path::Path;
use std::process::ExitCode;

const USAGE: &str = "kxed-bench-compare <baseline.json> <current.json> [tolerance]";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(true) => {
            println!("BENCH_COMPARE PASS");
            ExitCode::SUCCESS
        }
        Ok(false) => {
            println!("BENCH_COMPARE FAIL");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("FAIL: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Vec<String>) -> Result<bool, String> {
    let [old, new, rest @ ..] = args.as_slice() else {
        return Err(format!("usage: {USAGE}"));
    };
    let tolerance = match rest {
        [] => baseline::tolerance(None)?,
        [raw] => baseline::tolerance(Some(raw))?,
        _ => return Err(format!("usage: {USAGE}")),
    };
    let comparison = baseline::compare_files(Path::new(old), Path::new(new), tolerance)?;
    for line in &comparison.lines {
        println!("{line}");
    }
    for failure in &comparison.failures {
        println!("FAIL {failure}");
    }
    Ok(comparison.failures.is_empty())
}
