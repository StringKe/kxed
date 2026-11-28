//! `init_tracing` 装的是进程级 subscriber，一个测试 binary 只能装一次，所以只有这一个用例。

use tracing::Level;

#[test]
fn rust_log_wins_over_the_default_filter() {
    std::env::set_var("RUST_LOG", "debug");
    kxed_tauri::init_tracing("error");
    assert!(tracing::enabled!(Level::DEBUG), "RUST_LOG=debug applies");
    assert!(!tracing::enabled!(Level::TRACE));
}
