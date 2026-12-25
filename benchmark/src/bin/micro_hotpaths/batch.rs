use super::messages::median;
use kxed::plugins::livecell::sdui::table::{FilterValueErrorKind, TableQuery};
use kxed::serde_json::{Value, json};
use std::hint::black_box;
use std::time::Instant;

pub(super) fn run() {
    for (size, distinct) in [(1, 1), (32, 8), (10_000, 100), (10_000, 10_000)] {
        let expected: Vec<_> = (0..distinct).map(|n| format!("账号-{n:08}")).collect();
        let values: Vec<_> = expected
            .iter()
            .map(String::as_str)
            .cycle()
            .take(size)
            .collect();
        let raw = values.join("， ");
        let cases = [("text", Value::String(raw)), ("array", json!(values))];
        for (kind, value) in cases {
            let query = TableQuery::new().with_filter("accounts", value);
            for limit in [distinct, distinct / 2] {
                let read = || black_box(&query).filter_batch("accounts", black_box(limit));
                if limit == distinct {
                    assert_eq!(read().unwrap(), expected);
                } else {
                    assert_eq!(
                        read().unwrap_err().kind,
                        FilterValueErrorKind::TooManyItems {
                            actual: limit + 1,
                            max: limit
                        }
                    );
                }
                let iterations = if size > 100 { 10 } else { 5_000 };
                let ns = median(|| {
                    let start = Instant::now();
                    for _ in 0..iterations {
                        let _ = black_box(read());
                    }
                    start.elapsed().as_nanos() / iterations
                });
                println!(
                    "FILTER_BATCH kind={kind} size={size} distinct={distinct} limit={limit} median_ns={ns}"
                );
            }
        }
    }
}
