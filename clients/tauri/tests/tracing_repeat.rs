//! `init_tracing` 装的是进程级 subscriber，一个测试 binary 只能装一次，所以只有这一个用例。

use tracing::Level;

#[test]
#[allow(unsafe_code)]
fn without_rust_log_the_default_applies_and_a_second_install_changes_nothing() {
    // SAFETY: 独立测试二进制仅此单个用例，串行改写 RUST_LOG 无并发读。
    unsafe {
        std::env::remove_var("RUST_LOG");
    }
    kxed_tauri::init_tracing("warn");
    assert!(tracing::enabled!(Level::WARN));
    assert!(
        !tracing::enabled!(Level::INFO),
        "the default filter is warn"
    );

    // SAFETY: 独立测试二进制仅此单个用例，串行改写 RUST_LOG 无并发读。
    unsafe {
        std::env::set_var("RUST_LOG", "trace");
    }
    kxed_tauri::init_tracing("trace");
    assert!(
        !tracing::enabled!(Level::INFO),
        "the subscriber installed first stays in place"
    );
}
