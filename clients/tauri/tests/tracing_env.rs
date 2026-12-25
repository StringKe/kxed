//! `init_tracing` 装的是进程级 subscriber，一个测试 binary 只能装一次，所以只有这一个用例。

use tracing::Level;

#[test]
#[allow(unsafe_code)]
fn rust_log_wins_over_the_default_filter() {
    // SAFETY: 独立测试二进制仅此单个用例，串行设置 RUST_LOG 无并发读。
    unsafe {
        std::env::set_var("RUST_LOG", "debug");
    }
    kxed_tauri::init_tracing("error");
    assert!(tracing::enabled!(Level::DEBUG), "RUST_LOG=debug applies");
    assert!(!tracing::enabled!(Level::TRACE));
}
