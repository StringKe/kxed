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

fn main() {}
