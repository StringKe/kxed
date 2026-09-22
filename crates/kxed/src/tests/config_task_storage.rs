#[test]
fn task_storage_defaults_and_source_precedence_reach_typed_settings() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(root.path().join("config/tasks.toml"), "[storage]\nlease_duration = '15s'\npoll_interval = '250ms'\n").unwrap();
    std::fs::write(root.path().join(".env"), "KXED__TASKS__STORAGE__LEASE_DURATION=12s\nKXED__TASKS__STORAGE__POLL_INTERVAL=200ms\n").unwrap();
    for (files, dotenv, expected_lease, expected_poll) in [(false, false, 30, 100), (true, false, 15, 250), (true, true, 12, 200)] {
        let repository = ConfigLoader::testing().root(root.path()).read_files(files).read_dotenv(dotenv).load().unwrap();
        let settings = RuntimeConfig::from_repository(repository).unwrap().into_parts().task;
        assert_eq!(settings.storage_lease_duration, std::time::Duration::from_secs(expected_lease));
        assert_eq!(settings.storage_poll_interval, std::time::Duration::from_millis(expected_poll));
    }
    let repository = ConfigLoader::testing().root(root.path()).read_files(true).read_dotenv(true)
        .with_override("tasks.storage.lease_duration", "9s").unwrap().load().unwrap();
    assert_eq!(RuntimeConfig::from_repository(repository).unwrap().into_parts().task.storage_lease_duration, std::time::Duration::from_secs(9));
}

#[test]
fn task_storage_invalid_durations_fail_closed_without_echoing_values() {
    for (key, value) in [
        ("tasks.storage.lease_duration", "25h"),
        ("tasks.storage.lease_duration", "0s"),
        ("tasks.storage.poll_interval", "0s"),
        ("tasks.storage.poll_interval", "11s"),
        ("tasks.storage.poll_interval", "postgres://sentinel-secret@invalid.example/tasks"),
    ] {
        let repository = ConfigLoader::testing().with_override(key, value).unwrap().load().unwrap();
        let error = RuntimeConfig::from_repository(repository).err().expect("invalid storage duration accepted");
        assert!(!error.to_string().contains(value), "configured value leaked: {error}");
    }
}
