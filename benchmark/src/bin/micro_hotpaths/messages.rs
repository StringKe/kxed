use kxed::AppErr;
use kxed::http::extract::FieldViolation;
use kxed::utils::text::truncate_chars_with_ellipsis;
use std::hint::black_box;
use std::time::Instant;

pub(super) fn median(mut sample: impl FnMut() -> u128) -> u128 {
    sample();
    let mut times = [0; 9];
    times.fill_with(&mut sample);
    times.sort_unstable();
    times[4]
}

pub(super) fn run() {
    for bytes in [16, 1024, 65_536, 1_048_576] {
        let text = "正文ab".repeat(bytes / 8);
        let iterations = if bytes > 16_384 { 500 } else { 50_000 };
        let head: String = text.chars().take(32).collect();
        let expected = if head == text { head } else { head + "..." };
        assert_eq!(truncate_chars_with_ellipsis(&text, 32), expected);
        let ns = median(|| {
            let start = Instant::now();
            for _ in 0..iterations {
                black_box(truncate_chars_with_ellipsis(
                    black_box(&text),
                    black_box(32),
                ));
            }
            start.elapsed().as_nanos() / iterations
        });
        println!("TEXT_PREVIEW bytes={bytes} max=32 per_op_ns={ns}");
    }
    for n in [1, 32, 1024, 32_768] {
        let mut error = AppErr::unprocessable("invalid");
        for i in 0..n {
            error = error.with_violation(FieldViolation::new("title", "rule", format!("消息{i}")));
        }
        let body = error.body();
        let ns = median(|| {
            let copy = body.clone();
            let start = Instant::now();
            let decoded = AppErr::from_error_body(black_box(copy));
            let elapsed = start.elapsed().as_nanos();
            assert_eq!(decoded.field_errors(), error.field_errors());
            assert_eq!(decoded.body(), body);
            elapsed
        });
        println!("FIELD_ERRORS n={n} per_op_ns={ns}");
    }
}
