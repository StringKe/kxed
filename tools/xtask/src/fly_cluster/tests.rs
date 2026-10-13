use super::{run_args, USAGE};

#[test]
fn unknown_or_extra_arguments_are_rejected_with_the_usage() {
    let rejected: [&[&str]; 4] = [
        &["hosts"],
        &["host", "partition"],
        &["partition", "--only"],
        &["--list"],
    ];
    for args in rejected {
        let args: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let error = run_args(&args).unwrap_err().to_string();
        assert!(error.contains(USAGE), "{args:?}: {error}");
    }
}
