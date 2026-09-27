#[test]
fn invalid_task_concurrency_env_is_rejected() {
    const CHILD_VALUE: &str = "KXED_TEST_TASK_CONCURRENCY_CHILD";
    if let Ok(value) = std::env::var(CHILD_VALUE) {
        let error = match kxed::RuntimeConfig::load() {
            Ok(_) => panic!("KXED__TASKS__CONCURRENCY={value:?} unexpectedly loaded"),
            Err(error) => error,
        };
        assert!(
            error
                .to_string()
                .contains("concurrency must be in 1..=4096"),
            "unexpected config error: {error}"
        );
        return;
    }

    for value in ["0", "4097", "-1", "invalid"] {
        let status = std::process::Command::new(std::env::current_exe().expect("test executable"))
            .arg("--exact")
            .arg("runtime_surface::config::invalid_task_concurrency_env_is_rejected")
            .arg("--nocapture")
            .env(CHILD_VALUE, value)
            .env("KXED__TASKS__CONCURRENCY", value)
            .status()
            .expect("spawn isolated config test");
        assert!(
            status.success(),
            "KXED__TASKS__CONCURRENCY={value:?} child failed"
        );
    }
}
