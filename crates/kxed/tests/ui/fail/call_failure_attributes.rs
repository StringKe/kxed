use kxed::CallFailure;

#[derive(CallFailure)]
enum Missing {
    Plain,
}

#[derive(CallFailure)]
enum Contradiction {
    #[call_failure(code = "ran", class = not_executed, executed = true)]
    Ran,
}

#[derive(CallFailure)]
enum BadCode {
    #[call_failure(code = "Sold-Out")]
    SoldOut,
}

#[derive(CallFailure)]
enum SettledUnavailable {
    #[call_failure(code = "gone", status = 503)]
    Gone,
}

#[derive(CallFailure)]
enum PartialStatus {
    #[call_failure(code = "missing", status = 404)]
    Missing,
    #[call_failure(code = "blocked")]
    Blocked,
}

fn main() {}
