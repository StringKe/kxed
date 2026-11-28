#[test]
fn invalid_task_concurrency_env_is_rejected() {
    const CHILD_VALUE: &str = "KXED_TEST_TASK_CHILD_CONCURRENCY";
    if let Ok(value) = std::env::var(CHILD_VALUE) {
        let report = kxed::App::new().check_config();
        assert!(
            report
                .errors
                .iter()
                .any(|error| error.contains("concurrency must be in 1..=4096")),
            "KXED__TASKS__CONCURRENCY={value:?}: {report}"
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
